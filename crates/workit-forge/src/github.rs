//! GitHub's GraphQL API, https://docs.github.com/en/graphql: a look's
//! threads, then its branches, fifty to a query, which GitHub answers in a
//! few seconds and counts as a few points. What people wrote on a thread is
//! counted from its comments, and on a pull request also its reviews and
//! the comments in each, leaving out the token's owner's. A pull request's
//! CI is its latest commit's checks and statuses, rolled up.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::process::Command;

use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use workit_core::watch::{Checks, Snapshot, State};

use crate::address::{Kind, Repository, Thread};
use crate::http::{Auth, Http};
use crate::{Asked, Error, Found, Left, Memo, by_other, by_others};

/// How many threads or branches one query asks for: fifty take about four
/// seconds, well under the ten GitHub allows a query.
const CHUNK: usize = 50;

const WRITTEN: &str = "author { login }";
const REVIEW: &str = "author { login } comments { totalCount }";

/// Asks for the threads, then the branches, a chunk to a query, until the
/// host asks to wait.
pub fn look<T, B>(http: &Http, host: &str, auth: Option<&Auth>, asked: Asked<T, B>, found: &mut Found<T, B>) {
    let graphql = Graphql { http, url: graphql(host), auth, left: Cell::new(None) };
    let looked = graphql.threads(asked.threads, found).and_then(|()| graphql.branches(asked.branches, found));
    if let Err(error) = looked {
        found.note(error);
    }
    found.left.extend(graphql.left.get());
}

struct Graphql<'a> {
    http: &'a Http,
    url: String,
    auth: Option<&'a Auth>,
    /// The limit as the last answer left it.
    left: Cell<Option<Left>>,
}

impl Graphql<'_> {
    /// Reads the threads; fails only when the host asks to wait.
    fn threads<T, B>(&self, threads: Vec<(T, Thread, Option<Memo>)>, found: &mut Found<T, B>) -> Result<(), Error> {
        for chunk in chunks(threads) {
            let fields = chunk.iter().enumerate().map(|(index, (_, thread, _))| format!("t{index}: {}", thread_fields(thread)));
            let Some(mut answered) = self.answered::<Holder, _, _>(fields, found)? else { continue };
            for (index, (key, thread, _)) in chunk.into_iter().enumerate() {
                let node = answered.take(&format!("t{index}"), &thread.to_string()).and_then(|holder| holder.thread.ok_or_else(|| missing(&thread)));
                match node.and_then(|node| self.memo(&thread, node)) {
                    Ok(memo) => found.threads.push((key, memo)),
                    Err(error) if matches!(error, Error::Limited { .. }) => return Err(error),
                    Err(error) => found.failed.push(error),
                }
            }
        }
        Ok(())
    }

    /// Finds the pull requests made from each branch, from the repository
    /// or a fork of it; fails only when the host asks to wait.
    fn branches<T, B>(&self, branches: Vec<(B, Repository, String)>, found: &mut Found<T, B>) -> Result<(), Error> {
        for chunk in chunks(branches) {
            let fields = chunk.iter().enumerate().map(|(index, (_, repository, branch))| {
                format!("b{index}: {} {{ pullRequests(headRefName: {}, first: 100) {{ nodes {{ number }} }} }}", repository_field(repository), quoted(branch))
            });
            let Some(mut answered) = self.answered::<Branch, _, _>(fields, found)? else { continue };
            for (index, (key, repository, _)) in chunk.into_iter().enumerate() {
                match answered.take(&format!("b{index}"), &format!("https://{}/{}", repository.host, repository.project)) {
                    Ok(branch) => {
                        let pulls = branch.pull_requests.nodes.into_iter().map(|pull| Thread { repository: repository.clone(), kind: Kind::PullRequest, number: pull.number });
                        found.branches.push((key, pulls.collect()));
                    }
                    Err(error) => found.failed.push(error),
                }
            }
        }
        Ok(())
    }

    /// What each aliased field answered, or none when the query failed for
    /// a reason other than a limit.
    fn answered<D: DeserializeOwned, T, B>(&self, fields: impl Iterator<Item = String>, found: &mut Found<T, B>) -> Result<Option<Answered<D>>, Error> {
        match self.query::<D>(&fields.collect::<Vec<_>>().join(" ")) {
            Ok(answered) => Ok(Some(answered)),
            Err(error) if matches!(error, Error::Limited { .. }) => Err(error),
            Err(error) => {
                found.failed.push(error);
                Ok(None)
            }
        }
    }

    fn query<D: DeserializeOwned>(&self, fields: &str) -> Result<Answered<D>, Error> {
        let (response, left): (Response<D>, _) = self.http.post(&self.url, &json!({ "query": format!("query {{ {fields} }}") }), self.auth)?;
        self.left.set(left.or(self.left.get()));
        match response.data {
            Some(data) => Ok(Answered { data, problems: response.errors }),
            None => Err(Error::Query { url: self.url.clone(), message: messages(&response.errors) }),
        }
    }

    fn memo(&self, thread: &Thread, node: Node) -> Result<Memo, Error> {
        let snapshot = match node {
            Node::Issue(issue) => {
                let comments = self.all(thread, "Issue", "comments", WRITTEN, issue.comments)?;
                let comments = by_others(self.auth, comments.iter().map(Written::author));
                Snapshot { title: issue.title, state: issue.state.into(), updated: issue.updated_at, comments, checks: None }
            }
            Node::PullRequest(pull) => {
                let comments = self.all(thread, "PullRequest", "comments", WRITTEN, pull.comments)?;
                let reviews = self.all(thread, "PullRequest", "reviews", REVIEW, pull.reviews)?;
                let reviewed = reviews.iter().filter(|review| by_other(self.auth, review.author())).map(|review| 1 + review.comments.total_count);
                let comments = by_others(self.auth, comments.iter().map(Written::author)) + reviewed.sum::<u32>();
                let state = State::from(pull.state);
                let rollup = pull.commits.nodes.into_iter().next().and_then(|node| node.commit.status_check_rollup);
                let checks = rollup.filter(|_| state == State::Open).map(|rollup| rollup.state.into());
                Snapshot { title: pull.title, state, updated: pull.updated_at, comments, checks }
            }
        };
        Ok(Memo { snapshot, etag: None })
    }

    /// Every node of the list on the thread, which is `on` an Issue or a
    /// PullRequest, asking for the pages after the first.
    fn all<N: DeserializeOwned>(&self, thread: &Thread, on: &str, list: &str, fields: &str, mut page: Page<N>) -> Result<Vec<N>, Error> {
        let mut nodes = Vec::new();
        loop {
            nodes.append(&mut page.nodes);
            let Some(after) = page.page_info.end_cursor.filter(|_| page.page_info.has_next_page) else { return Ok(nodes) };
            let paged = page_field(list, fields, Some(&after));
            let field = format!("t: {} {{ issueOrPullRequest(number: {}) {{ ... on {on} {{ page: {paged} }} }} }}", repository_field(&thread.repository), thread.number);
            let mut answered = self.query::<Paged<N>>(&field)?;
            page = answered.take("t", &thread.to_string())?.thread.ok_or_else(|| missing(thread))?.page;
        }
    }
}

/// The aliased fields a query answered, and the problems GitHub had with
/// some of them.
struct Answered<D> {
    data: BTreeMap<String, Option<D>>,
    problems: Vec<Problem>,
}

impl<D> Answered<D> {
    /// What the alias answered, or why it did not, said of `what`.
    fn take(&mut self, alias: &str, what: &str) -> Result<D, Error> {
        self.data.remove(alias).flatten().ok_or_else(|| {
            let problems: Vec<&Problem> = self.problems.iter().filter(|problem| problem.path.first().and_then(|first| first.as_str()) == Some(alias)).collect();
            let message = if problems.is_empty() { "not found".to_owned() } else { problems.iter().map(|problem| problem.message.as_str()).collect::<Vec<_>>().join("; ") };
            Error::Query { url: what.to_owned(), message }
        })
    }
}

fn missing(thread: &Thread) -> Error {
    Error::Query { url: thread.to_string(), message: "neither an issue nor a pull request".into() }
}

fn messages(problems: &[Problem]) -> String {
    problems.iter().map(|problem| problem.message.as_str()).collect::<Vec<_>>().join("; ")
}

/// The items, a chunk at a time.
fn chunks<I>(items: Vec<I>) -> impl Iterator<Item = Vec<I>> {
    let mut items = items.into_iter();
    std::iter::from_fn(move || Some(items.by_ref().take(CHUNK).collect::<Vec<_>>()).filter(|chunk| !chunk.is_empty()))
}

/// The fields a thread is read from, either kind. A rollup's state counts
/// a failed check only when its contexts are asked for too.
fn thread_fields(thread: &Thread) -> String {
    let comments = page_field("comments", WRITTEN, None);
    let reviews = page_field("reviews", REVIEW, None);
    let rollup = "commits(last: 1) { nodes { commit { statusCheckRollup { state contexts(first: 1) { totalCount } } } } }";
    format!(
        "{} {{ issueOrPullRequest(number: {}) {{ __typename \
         ... on Issue {{ title state updatedAt {comments} }} \
         ... on PullRequest {{ title state updatedAt {comments} {reviews} {rollup} }} }} }}",
        repository_field(&thread.repository),
        thread.number
    )
}

fn page_field(list: &str, fields: &str, after: Option<&str>) -> String {
    let after = after.map(|after| format!(", after: {}", quoted(after))).unwrap_or_default();
    format!("{list}(first: 100{after}) {{ pageInfo {{ hasNextPage endCursor }} nodes {{ {fields} }} }}")
}

fn repository_field(repository: &Repository) -> String {
    let (owner, name) = repository.project.split_once('/').unwrap_or((&repository.project, ""));
    format!("repository(owner: {}, name: {})", quoted(owner), quoted(name))
}

/// A GraphQL string: JSON's quoting is GraphQL's.
fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// The token `gh` uses for the host, and whose it is.
pub fn auth(http: &Http, host: &str) -> Option<Auth> {
    let token = token(host)?;
    let mut auth = Auth { header: "Authorization", value: format!("Bearer {token}"), owner: None };
    auth.owner = http.fetch::<User>(&format!("{}/user", api(host)), Some(&auth)).ok().map(|user| user.login);
    Some(auth)
}

/// The token `gh` uses for the host: its environment variables first, as
/// `gh` reads them, then what `gh auth login` stored.
pub fn token(host: &str) -> Option<String> {
    let variables = match host {
        "github.com" => ["GH_TOKEN", "GITHUB_TOKEN"],
        _ => ["GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"],
    };
    let token = variables.iter().find_map(|variable| std::env::var(variable).ok().filter(|token| !token.is_empty()));
    token.or_else(|| stored_token(host))
}

fn stored_token(host: &str) -> Option<String> {
    let output = Command::new("gh").args(["auth", "token", "--hostname", host]).output().ok()?;
    let token = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !token.is_empty()).then_some(token)
}

fn api(host: &str) -> String {
    match host {
        "github.com" => "https://api.github.com".to_owned(),
        host => format!("https://{host}/api/v3"),
    }
}

fn graphql(host: &str) -> String {
    match host {
        "github.com" => "https://api.github.com/graphql".to_owned(),
        host => format!("https://{host}/api/graphql"),
    }
}

#[derive(Deserialize)]
struct Response<D> {
    data: Option<BTreeMap<String, Option<D>>>,
    #[serde(default)]
    errors: Vec<Problem>,
}

/// A problem GitHub had with the query, and the aliased field it had it
/// with, if any.
#[derive(Deserialize)]
struct Problem {
    message: String,
    #[serde(default)]
    path: Vec<serde_json::Value>,
}

/// A repository's issue or pull request, none if it has no such number.
#[derive(Deserialize)]
struct Holder {
    #[serde(rename = "issueOrPullRequest")]
    thread: Option<Node>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum Node {
    Issue(Issue),
    PullRequest(Pull),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Issue {
    title: String,
    state: Standing,
    updated_at: Timestamp,
    comments: Page<Written>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    title: String,
    state: Standing,
    updated_at: Timestamp,
    comments: Page<Written>,
    reviews: Page<Review>,
    commits: Nodes<Commits>,
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Standing {
    Open,
    Closed,
    /// Only a pull request merges.
    Merged,
}

impl From<Standing> for State {
    fn from(standing: Standing) -> State {
        match standing {
            Standing::Open => State::Open,
            Standing::Closed => State::Closed,
            Standing::Merged => State::Merged,
        }
    }
}

/// One page of a list.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<N> {
    page_info: PageInfo,
    nodes: Vec<N>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

/// A later page of a thread's list.
#[derive(Deserialize)]
struct Paged<N> {
    #[serde(rename = "issueOrPullRequest")]
    thread: Option<PagedNode<N>>,
}

#[derive(Deserialize)]
struct PagedNode<N> {
    page: Page<N>,
}

#[derive(Deserialize)]
struct Nodes<N> {
    nodes: Vec<N>,
}

/// A comment. Its author is none once their account is gone.
#[derive(Deserialize)]
struct Written {
    author: Option<User>,
}

impl Written {
    fn author(&self) -> Option<&str> {
        self.author.as_ref().map(|user| user.login.as_str())
    }
}

/// A review, and the comments it left on the code.
#[derive(Deserialize)]
struct Review {
    author: Option<User>,
    comments: Count,
}

impl Review {
    fn author(&self) -> Option<&str> {
        self.author.as_ref().map(|user| user.login.as_str())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Count {
    total_count: u32,
}

#[derive(Deserialize)]
struct User {
    login: String,
}

#[derive(Deserialize)]
struct Commits {
    commit: Commit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Rollup {
    state: Rolled,
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Rolled {
    Success,
    Pending,
    /// A required check that has not reported yet.
    Expected,
    /// Failure, error, or one GitHub adds later.
    #[serde(other)]
    Failed,
}

impl From<Rolled> for Checks {
    fn from(rolled: Rolled) -> Checks {
        match rolled {
            Rolled::Success => Checks::Passed,
            Rolled::Pending | Rolled::Expected => Checks::Pending,
            Rolled::Failed => Checks::Failed,
        }
    }
}

/// The pull requests made from a branch.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Branch {
    pull_requests: Nodes<Listed>,
}

#[derive(Deserialize)]
struct Listed {
    number: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread() -> Thread {
        "https://github.com/owner/name/pull/1".parse().unwrap()
    }

    /// The snapshot of one aliased answer, the token being `me`'s.
    fn read(node: &str) -> Result<Snapshot, Error> {
        let http = Http::new();
        let auth = Auth { header: "Authorization", value: String::new(), owner: Some("me".into()) };
        let graphql = Graphql { http: &http, url: graphql("github.com"), auth: Some(&auth), left: Cell::new(None) };
        let response: Response<Holder> = serde_json::from_str(&format!(r#"{{"data": {{"t0": {{"issueOrPullRequest": {node}}}}}}}"#)).unwrap();
        let mut answered = Answered { data: response.data.unwrap(), problems: response.errors };
        let node = answered.take("t0", "thread")?.thread.ok_or_else(|| missing(&thread()))?;
        graphql.memo(&thread(), node).map(|memo| memo.snapshot)
    }

    fn page(nodes: &str) -> String {
        format!(r#"{{"pageInfo": {{"hasNextPage": false, "endCursor": null}}, "nodes": [{nodes}]}}"#)
    }

    fn pull(state: &str, rollup: &str) -> String {
        let comments = page(r#"{"author": {"login": "me"}}, {"author": {"login": "reviewer"}}, {"author": null}"#);
        let reviews = page(r#"{"author": {"login": "reviewer"}, "comments": {"totalCount": 3}}, {"author": {"login": "me"}, "comments": {"totalCount": 5}}"#);
        format!(
            r#"{{"__typename": "PullRequest", "title": "t", "state": "{state}", "updatedAt": "2026-12-17T00:00:00Z",
                "comments": {comments}, "reviews": {reviews},
                "commits": {{"nodes": [{{"commit": {{"statusCheckRollup": {rollup}}}}}]}}}}"#
        )
    }

    #[test]
    fn what_others_wrote_counts_their_comments_reviews_and_the_comments_in_them() {
        let snapshot = read(&pull("OPEN", "null")).unwrap();
        assert_eq!(snapshot.comments, 2 + 1 + 3, "two comments, a review and its three comments; none of mine");
    }

    #[test]
    fn an_open_pull_requests_checks_are_its_rollup() {
        let checks = |rolled: &str| read(&pull("OPEN", &format!(r#"{{"state": "{rolled}"}}"#))).unwrap().checks;
        assert_eq!(checks("SUCCESS"), Some(Checks::Passed));
        assert_eq!(checks("EXPECTED"), Some(Checks::Pending));
        assert_eq!(checks("ERROR"), Some(Checks::Failed));
        assert_eq!(checks("SOMETHING_NEW"), Some(Checks::Failed));
        assert_eq!(read(&pull("OPEN", "null")).unwrap().checks, None, "no check reported yet");
    }

    #[test]
    fn a_pull_request_that_is_through_has_no_checks() {
        let snapshot = read(&pull("MERGED", r#"{"state": "FAILURE"}"#)).unwrap();
        assert_eq!((snapshot.state, snapshot.checks), (State::Merged, None));
    }

    #[test]
    fn an_issue_has_comments_and_no_checks() {
        let comments = page(r#"{"author": {"login": "reviewer"}}"#);
        let issue = format!(r#"{{"__typename": "Issue", "title": "t", "state": "CLOSED", "updatedAt": "2026-12-17T00:00:00Z", "comments": {comments}}}"#);
        let snapshot = read(&issue).unwrap();
        assert_eq!((snapshot.state, snapshot.comments, snapshot.checks), (State::Closed, 1, None));
    }

    #[test]
    fn a_missing_thread_says_what_github_said_of_it() {
        let response: Response<Holder> = serde_json::from_str(
            r#"{"data": {"t0": null, "t1": {"issueOrPullRequest": null}},
                "errors": [{"type": "NOT_FOUND", "path": ["t0"], "message": "Could not resolve to a Repository"}]}"#,
        )
        .unwrap();
        let mut answered = Answered { data: response.data.unwrap(), problems: response.errors };
        assert!(matches!(answered.take("t0", "a"), Err(Error::Query { message, .. }) if message == "Could not resolve to a Repository"));
        assert!(matches!(answered.take("t1", "b"), Ok(Holder { thread: None })));
    }

    #[test]
    fn a_rollup_is_asked_with_its_contexts() {
        assert!(thread_fields(&thread()).contains("statusCheckRollup { state contexts"), "without them a failed commit reads SUCCESS");
    }

    #[test]
    fn names_are_quoted_as_graphql_strings() {
        assert_eq!(quoted(r#"a"b\c"#), r#""a\"b\\c""#);
    }

    #[test]
    fn what_the_token_owner_wrote_is_no_news() {
        let mut auth = Auth { header: "Authorization", value: String::new(), owner: None };
        let authors = [Some("me"), Some("reviewer"), None];
        assert_eq!(by_others(Some(&auth), authors), 3, "while the owner is not known, everyone is someone else");
        auth.owner = Some("me".into());
        assert_eq!(by_others(Some(&auth), authors), 2, "a gone account is someone else");
        assert_eq!(by_others(None, authors), 3);
    }
}
