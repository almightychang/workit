//! GitHub's REST API, https://docs.github.com/en/rest. What people wrote
//! on a thread is counted from its comments, and on a pull request also its
//! review comments and reviews, leaving out the token's owner's. A pull
//! request's CI is its latest commit's checks: check runs, which GitHub Actions reports, and
//! statuses, which other CI services report. Neither is part of the pull
//! request, so its ETag does not cover them.

use std::process::Command;

use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use workit_core::watch::{Checks, Snapshot, State};

use crate::{Error, Memo, by_others, unchanged};
use crate::address::{Kind, Repository, Thread};
use crate::http::{Auth, Etag, Http, Read};

pub fn get(http: &Http, thread: &Thread, auth: Option<&Auth>, last: Option<&Memo>) -> Result<Memo, Error> {
    let repos = repos(&thread.repository);
    match thread.kind {
        Kind::Issue => {
            let url = format!("{repos}/issues/{}", thread.number);
            match http.get::<Issue>(&url, auth, last)? {
                Some((issue, etag)) => {
                    let comments = written(http, &[format!("{url}/comments")], auth)?;
                    Ok(Memo { snapshot: issue.snapshot(comments), etag, ci: None })
                }
                None => unchanged(last, &url),
            }
        }
        Kind::PullRequest => pull(http, &repos, thread.number, auth, last),
    }
}

/// A pull request, and its CI while it is open, each asked with the ETag
/// of its last answer.
fn pull(http: &Http, repos: &str, number: u64, auth: Option<&Auth>, last: Option<&Memo>) -> Result<Memo, Error> {
    let url = format!("{repos}/pulls/{number}");
    let (snapshot, etag, ci) = match http.get::<Pull>(&url, auth, last)? {
        Some((pull, etag)) => {
            let same_commit = last.and_then(|last| last.ci.clone()).filter(|ci| ci.sha == pull.head.sha);
            let ci = same_commit.unwrap_or_else(|| Ci { sha: pull.head.sha.clone(), ..Ci::default() });
            let lists = [format!("{repos}/issues/{number}/comments"), format!("{url}/comments"), format!("{url}/reviews")];
            (pull.snapshot(written(http, &lists, auth)?), etag, ci)
        }
        None => {
            let last = unchanged(last, &url)?;
            (last.snapshot, last.etag, last.ci.unwrap_or_default())
        }
    };
    let ci = if snapshot.state == State::Open { ci.read(http, repos, auth)? } else { ci };
    Ok(Memo { snapshot: Snapshot { checks: ci.checks(), ..snapshot }, etag, ci: Some(ci) })
}

/// How many comments or reviews in the lists others wrote.
fn written(http: &Http, lists: &[String], auth: Option<&Auth>) -> Result<u32, Error> {
    let mut count = 0;
    for list in lists {
        let written: Vec<Written> = http.list(list, &[], auth)?;
        count += by_others(auth, written.iter().map(|written| written.user.as_ref().map(|user| user.login.as_str())));
    }
    Ok(count)
}

/// A comment or a review. Its author is none once their account is gone.
#[derive(Deserialize)]
struct Written {
    user: Option<User>,
}

#[derive(Deserialize)]
struct User {
    login: String,
}

/// What a commit's checks last said, each kind with its own ETag.
#[derive(Debug, Clone, Default)]
pub struct Ci {
    sha: String,
    runs: Answer,
    statuses: Answer,
}

#[derive(Debug, Clone, Default)]
struct Answer {
    etag: Option<Etag>,
    checks: Option<Checks>,
}

impl Read for Answer {
    fn etag(&self) -> Option<&Etag> {
        self.etag.as_ref()
    }
}

impl Ci {
    fn checks(&self) -> Option<Checks> {
        worst([self.runs.checks, self.statuses.checks].into_iter().flatten())
    }

    fn read(self, http: &Http, repos: &str, auth: Option<&Auth>) -> Result<Ci, Error> {
        let commit = format!("{repos}/commits/{}", self.sha);
        let runs = answer(http, &format!("{commit}/check-runs?per_page=100"), auth, self.runs, Runs::checks)?;
        let statuses = answer(http, &format!("{commit}/status"), auth, self.statuses, Statuses::checks)?;
        Ok(Ci { sha: self.sha, runs, statuses })
    }
}

/// What the resource says now, or what it said last while unchanged.
fn answer<T: DeserializeOwned>(http: &Http, url: &str, auth: Option<&Auth>, last: Answer, checks: fn(T) -> Option<Checks>) -> Result<Answer, Error> {
    Ok(match http.get::<T>(url, auth, Some(&last))? {
        Some((found, etag)) => Answer { etag, checks: checks(found) },
        None => last,
    })
}

/// A failure decides, even while other checks run; then a check still
/// running.
fn worst(checks: impl IntoIterator<Item = Checks>) -> Option<Checks> {
    checks.into_iter().max_by_key(|checks| match checks {
        Checks::Passed => 0,
        Checks::Pending => 1,
        Checks::Failed => 2,
    })
}

#[derive(Deserialize)]
struct Runs {
    check_runs: Vec<Run>,
}

/// A check run's conclusion, none until it completes.
#[derive(Deserialize)]
struct Run {
    conclusion: Option<Conclusion>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Conclusion {
    Success,
    Skipped,
    Neutral,
    /// Failure, cancelled, timed out, action required, stale, or one GitHub
    /// adds later.
    #[serde(other)]
    Failed,
}

impl Runs {
    fn checks(self) -> Option<Checks> {
        worst(self.check_runs.into_iter().map(|run| match run.conclusion {
            None => Checks::Pending,
            Some(Conclusion::Success | Conclusion::Skipped | Conclusion::Neutral) => Checks::Passed,
            Some(Conclusion::Failed) => Checks::Failed,
        }))
    }
}

/// The commit's statuses combined. With none, GitHub still says pending.
#[derive(Deserialize)]
struct Statuses {
    state: Combined,
    total_count: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Combined {
    Success,
    Pending,
    Failure,
    Error,
}

impl Statuses {
    fn checks(self) -> Option<Checks> {
        (self.total_count > 0).then_some(match self.state {
            Combined::Success => Checks::Passed,
            Combined::Pending => Checks::Pending,
            Combined::Failure | Combined::Error => Checks::Failed,
        })
    }
}

/// The pull requests made from the repository's own branch.
pub fn pull_requests(http: &Http, repository: &Repository, branch: &str, auth: Option<&Auth>) -> Result<Vec<Thread>, Error> {
    let owner = repository.project.split('/').next().unwrap_or_default();
    let head = format!("{owner}:{branch}");
    let pulls: Vec<Listed> = http.list(&format!("{}/pulls", repos(repository)), &[("head", &head), ("state", "all")], auth)?;
    Ok(pulls.into_iter().map(|pull| Thread { repository: repository.clone(), kind: Kind::PullRequest, number: pull.number }).collect())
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

fn repos(repository: &Repository) -> String {
    format!("{}/repos/{}", api(&repository.host), repository.project)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Standing {
    Open,
    Closed,
}

impl From<Standing> for State {
    fn from(standing: Standing) -> State {
        match standing {
            Standing::Open => State::Open,
            Standing::Closed => State::Closed,
        }
    }
}

#[derive(Deserialize)]
struct Issue {
    title: String,
    state: Standing,
    updated_at: Timestamp,
}

impl Issue {
    fn snapshot(self, comments: u32) -> Snapshot {
        Snapshot { title: self.title, state: self.state.into(), updated: self.updated_at, comments, checks: None }
    }
}

#[derive(Deserialize)]
struct Pull {
    title: String,
    state: Standing,
    merged_at: Option<Timestamp>,
    updated_at: Timestamp,
    head: Head,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
}

impl Pull {
    fn snapshot(self, comments: u32) -> Snapshot {
        let state = if self.merged_at.is_some() { State::Merged } else { self.state.into() };
        Snapshot { title: self.title, state, updated: self.updated_at, comments, checks: None }
    }
}

#[derive(Deserialize)]
struct Listed {
    number: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merged_pull_request_is_merged_whatever_its_state() {
        let pull: Pull = serde_json::from_str(
            r#"{"title": "t", "state": "closed", "merged_at": "2024-04-29T16:15:49Z",
                "updated_at": "2026-11-22T16:13:03Z", "head": {"sha": "a"}}"#,
        )
        .unwrap();
        assert_eq!(pull.snapshot(0).state, State::Merged);
    }

    #[test]
    fn a_closed_pull_request_is_not_merged() {
        let pull: Pull = serde_json::from_str(
            r#"{"title": "t", "state": "closed", "merged_at": null,
                "updated_at": "2026-11-22T16:13:03Z", "head": {"sha": "a"}}"#,
        )
        .unwrap();
        assert_eq!(pull.snapshot(0).state, State::Closed);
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

    #[test]
    fn a_failed_check_decides_then_one_still_running() {
        let runs = |json: &str| serde_json::from_str::<Runs>(&format!(r#"{{"check_runs": [{json}]}}"#)).unwrap().checks();
        assert_eq!(runs(r#"{"conclusion": "success"}, {"conclusion": "skipped"}"#), Some(Checks::Passed));
        assert_eq!(runs(r#"{"conclusion": "success"}, {"conclusion": null}"#), Some(Checks::Pending));
        assert_eq!(runs(r#"{"conclusion": null}, {"conclusion": "timed_out"}"#), Some(Checks::Failed));
        assert_eq!(runs(""), None);
    }

    #[test]
    fn no_statuses_are_no_checks_though_github_says_pending() {
        let statuses = |json: &str| serde_json::from_str::<Statuses>(json).unwrap().checks();
        assert_eq!(statuses(r#"{"state": "pending", "total_count": 0}"#), None);
        assert_eq!(statuses(r#"{"state": "error", "total_count": 2}"#), Some(Checks::Failed));
        let ci = Ci { runs: Answer { checks: Some(Checks::Passed), ..Answer::default() }, statuses: Answer { checks: Some(Checks::Pending), ..Answer::default() }, ..Ci::default() };
        assert_eq!(ci.checks(), Some(Checks::Pending));
    }
}
