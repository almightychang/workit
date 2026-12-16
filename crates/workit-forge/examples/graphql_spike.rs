//! Spike: can one GitHub GraphQL query stand in for a look's REST requests?
//! Reads every thread both ways and compares the snapshots, and finds each
//! Work's branch pull requests both ways, timing and costing the queries.
//!
//! cargo run -p workit-forge --example graphql_spike -- <threads> <branches> [chunk...]
//! `threads`: one thread page per line. `branches`: `<work>\t<project url>` per line.

use std::collections::BTreeSet;
use std::process::Command;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Value, json};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use workit_core::watch::{Checks, Snapshot, State};
use workit_forge::{Forge, Kind, Repository, Site, Thread};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let threads: Vec<Thread> = lines(&args[0]).iter().filter_map(|url| url.parse().ok()).filter(|thread: &Thread| thread.repository.site == Site::GitHub).collect();
    let branches: Vec<(String, Repository)> = lines(&args[1])
        .iter()
        .filter_map(|line| {
            let (work, url) = line.split_once('\t')?;
            Some((work.to_owned(), url.parse().ok()?)).filter(|(_, repository): &(String, Repository)| repository.site == Site::GitHub)
        })
        .collect();
    let chunks: Vec<usize> = args[2..].iter().map(|chunk| chunk.parse().unwrap()).collect();
    let graphql = GraphQl::new();
    let owner = graphql.query("viewer { login }").0["viewer"]["login"].as_str().map(str::to_owned);
    println!("owner {owner:?}, {} threads, {} branches", threads.len(), branches.len());

    let mut seen = Vec::new();
    for &chunk in &chunks {
        let (snapshots, report) = graphql.threads(&threads, chunk, owner.as_deref());
        println!("threads by {chunk:>3}: {report}");
        seen = snapshots;
    }
    let mut found = BTreeSet::new();
    for &chunk in &chunks {
        let (pulls, report) = graphql.branches(&branches, chunk);
        println!("branches by {chunk:>3}: {report}");
        found = pulls;
    }

    let forge = Forge::new();
    let used = rest_used();
    let started = Instant::now();
    let mut differ = 0;
    for (thread, graphql) in threads.iter().zip(&seen) {
        let rest = forge.get(thread, None).map(|memo| memo.snapshot().clone());
        match (rest, graphql) {
            (Ok(rest), Some(graphql)) if rest == graphql.snapshot => {}
            (rest, graphql) => {
                differ += 1;
                println!("DIFFER {thread}\n  rest    {rest:?}\n  graphql {graphql:?}");
            }
        }
    }
    println!("threads by REST: {:.1}s, {} counted, {differ} of {} differ", started.elapsed().as_secs_f64(), rest_used() - used, threads.len());

    let used = rest_used();
    let started = Instant::now();
    let mut rest_found = BTreeSet::new();
    for (work, repository) in &branches {
        match forge.pull_requests(repository, &format!("workit/{work}")) {
            Ok(pulls) => rest_found.extend(pulls.into_iter().map(|pull| (work.clone(), pull.repository.project, pull.number))),
            Err(error) => println!("REST branch {work}: {error}"),
        }
    }
    println!("branches by REST: {:.1}s, {} counted", started.elapsed().as_secs_f64(), rest_used() - used);
    println!("found by REST only: {:?}", rest_found.difference(&found).collect::<Vec<_>>());
    println!("found by GraphQL only: {:?}", found.difference(&rest_found).collect::<Vec<_>>());
}

/// A thread as GraphQL read it, and whether a list was longer than one page.
#[derive(Debug)]
struct Seen {
    snapshot: Snapshot,
    truncated: bool,
}

struct GraphQl {
    agent: Agent,
    token: String,
}

impl GraphQl {
    fn new() -> GraphQl {
        let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
        let config = Agent::config_builder().tls_config(tls).http_status_as_error(false).user_agent("workit").timeout_global(Some(Duration::from_secs(60))).build();
        let output = Command::new("gh").args(["auth", "token"]).output().unwrap();
        GraphQl { agent: config.into(), token: String::from_utf8(output.stdout).unwrap().trim().to_owned() }
    }

    /// The data, the errors, and how long the query took.
    fn query(&self, fields: &str) -> (Value, Vec<String>, Duration) {
        let started = Instant::now();
        let query = format!("query {{ rateLimit {{ cost remaining }} {fields} }}");
        let mut response = self.agent.post("https://api.github.com/graphql").header("Authorization", &format!("Bearer {}", self.token)).send_json(json!({ "query": query })).unwrap();
        let status = response.status();
        let body: Value = response.body_mut().read_json().unwrap_or_else(|_| json!({ "errors": [{ "message": format!("{status}, not JSON") }] }));
        let errors = body["errors"].as_array().into_iter().flatten().map(|error| error["message"].as_str().unwrap_or_default().chars().take(140).collect()).collect();
        (body["data"].clone(), errors, started.elapsed())
    }

    fn threads(&self, threads: &[Thread], chunk: usize, owner: Option<&str>) -> (Vec<Option<Seen>>, Report) {
        let mut report = Report::default();
        let mut seen = Vec::new();
        for part in threads.chunks(chunk) {
            let fields: Vec<String> = part.iter().enumerate().map(|(index, thread)| thread_fields(index, thread)).collect();
            let (data, errors, took) = self.query(&fields.join(" "));
            report.add(&data, errors, took);
            seen.extend((0..part.len()).map(|index| read(&data[format!("t{index}")]["issueOrPullRequest"], owner)));
        }
        report.truncated = seen.iter().flatten().filter(|seen| seen.truncated).count();
        (seen, report)
    }

    fn branches(&self, branches: &[(String, Repository)], chunk: usize) -> (BTreeSet<(String, String, u64)>, Report) {
        let mut report = Report::default();
        let mut found = BTreeSet::new();
        for part in branches.chunks(chunk) {
            let fields: Vec<String> = part
                .iter()
                .enumerate()
                .map(|(index, (work, repository))| {
                    let (owner, name) = repository.project.split_once('/').unwrap();
                    format!(r#"b{index}: repository(owner: "{owner}", name: "{name}") {{ pullRequests(headRefName: "workit/{work}", first: 10) {{ nodes {{ number headRepositoryOwner {{ login }} }} }} }}"#)
                })
                .collect();
            let (data, errors, took) = self.query(&fields.join(" "));
            report.add(&data, errors, took);
            for (index, (work, repository)) in part.iter().enumerate() {
                for pull in data[format!("b{index}")]["pullRequests"]["nodes"].as_array().into_iter().flatten() {
                    let same_owner = pull["headRepositoryOwner"]["login"].as_str() == repository.project.split('/').next();
                    let project = if same_owner { repository.project.clone() } else { format!("{} (from a fork)", repository.project) };
                    found.insert((work.clone(), project, pull["number"].as_u64().unwrap()));
                }
            }
        }
        (found, report)
    }
}

fn thread_fields(index: usize, thread: &Thread) -> String {
    let (owner, name) = thread.repository.project.split_once('/').unwrap();
    let written = "totalCount nodes { author { login } }";
    let body = match thread.kind {
        Kind::Issue => format!("... on Issue {{ title state updatedAt comments(first: 100) {{ {written} }} }}"),
        Kind::PullRequest => format!(
            "... on PullRequest {{ title state updatedAt comments(first: 100) {{ {written} }} \
             reviews(first: 100) {{ totalCount nodes {{ author {{ login }} comments {{ totalCount }} }} }} \
             commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{ state contexts(first: 1) {{ totalCount }} }} }} }} }} }}"
        ),
    };
    format!(r#"t{index}: repository(owner: "{owner}", name: "{name}") {{ issueOrPullRequest(number: {}) {{ {body} }} }}"#, thread.number)
}

/// A thread as REST reads it: comments, then each review and the comments
/// in it, by others; CI only while open.
fn read(node: &Value, owner: Option<&str>) -> Option<Seen> {
    let by_others = |author: &Value| owner.is_none() || author["login"].as_str() != owner;
    let comments = node["comments"]["nodes"].as_array()?;
    let reviews = node["reviews"]["nodes"].as_array().cloned().unwrap_or_default();
    let written = comments.iter().filter(|comment| by_others(&comment["author"])).count() as u64
        + reviews.iter().filter(|review| by_others(&review["author"])).map(|review| 1 + review["comments"]["totalCount"].as_u64().unwrap_or(0)).sum::<u64>();
    let truncated = node["comments"]["totalCount"].as_u64() > Some(comments.len() as u64) || node["reviews"]["totalCount"].as_u64() > Some(reviews.len() as u64);
    let state = match node["state"].as_str()? {
        "OPEN" => State::Open,
        "MERGED" => State::Merged,
        _ => State::Closed,
    };
    let rollup = node["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"].as_str();
    let checks = (state == State::Open).then_some(rollup).flatten().map(|rollup| match rollup {
        "SUCCESS" => Checks::Passed,
        "PENDING" | "EXPECTED" => Checks::Pending,
        _ => Checks::Failed,
    });
    let snapshot = Snapshot { title: node["title"].as_str()?.to_owned(), state, updated: node["updatedAt"].as_str()?.parse::<Timestamp>().ok()?, comments: written as u32, checks };
    Some(Seen { snapshot, truncated })
}

#[derive(Default)]
struct Report {
    queries: usize,
    cost: u64,
    took: Vec<Duration>,
    errors: Vec<String>,
    truncated: usize,
}

impl Report {
    fn add(&mut self, data: &Value, errors: Vec<String>, took: Duration) {
        self.queries += 1;
        self.cost += data["rateLimit"]["cost"].as_u64().unwrap_or(0);
        self.took.push(took);
        self.errors.extend(errors);
    }
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let total: f64 = self.took.iter().map(Duration::as_secs_f64).sum();
        let slowest = self.took.iter().max().map_or(0.0, Duration::as_secs_f64);
        write!(f, "{} queries, cost {}, {total:.1}s in all, slowest {slowest:.1}s, {} truncated, errors {:?}", self.queries, self.cost, self.truncated, self.errors)
    }
}

/// What REST requests the token spent so far this hour; asking costs none.
fn rest_used() -> i64 {
    let output = Command::new("gh").args(["api", "rate_limit", "--jq", ".resources.core.used"]).output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().parse().unwrap()
}

fn lines(path: &str) -> Vec<String> {
    std::fs::read_to_string(path).unwrap().lines().map(str::to_owned).collect()
}
