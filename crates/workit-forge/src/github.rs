//! GitHub's REST API, https://docs.github.com/en/rest. A pull request's CI is its
//! latest commit's checks: check runs, which GitHub Actions reports, and
//! statuses, which other CI services report. Neither is part of the pull
//! request, so its ETag does not cover them.

use std::process::Command;

use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use workit_core::watch::{Checks, Snapshot, State};

use crate::{Error, Memo, unchanged};
use crate::address::{Kind, Repository, Thread};
use crate::http::{Auth, Etag, Http, Read};

pub fn get(http: &Http, thread: &Thread, auth: Option<&Auth>, last: Option<&Memo>) -> Result<Memo, Error> {
    let repos = repos(&thread.repository);
    match thread.kind {
        Kind::Issue => {
            let url = format!("{repos}/issues/{}", thread.number);
            match http.get::<Issue>(&url, auth, last)? {
                Some((issue, etag)) => Ok(Memo { snapshot: issue.into(), etag, ci: None }),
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
            (Snapshot::from(pull), etag, ci)
        }
        None => {
            let last = unchanged(last, &url)?;
            (last.snapshot, last.etag, last.ci.unwrap_or_default())
        }
    };
    let ci = if snapshot.state == State::Open { ci.read(http, repos, auth)? } else { ci };
    Ok(Memo { snapshot: Snapshot { checks: ci.checks(), ..snapshot }, etag, ci: Some(ci) })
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

/// The token `gh` uses for the host: its environment variables first, as
/// `gh` reads them, then what `gh auth login` stored.
pub fn auth(host: &str) -> Option<Auth> {
    let variables = match host {
        "github.com" => ["GH_TOKEN", "GITHUB_TOKEN"],
        _ => ["GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"],
    };
    let token = variables.iter().find_map(|variable| std::env::var(variable).ok().filter(|token| !token.is_empty()));
    let token = token.or_else(|| stored_token(host))?;
    Some(Auth { header: "Authorization", value: format!("Bearer {token}") })
}

fn stored_token(host: &str) -> Option<String> {
    let output = Command::new("gh").args(["auth", "token", "--hostname", host]).output().ok()?;
    let token = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !token.is_empty()).then_some(token)
}

fn repos(repository: &Repository) -> String {
    let api = match repository.host.as_str() {
        "github.com" => "https://api.github.com".to_owned(),
        host => format!("https://{host}/api/v3"),
    };
    format!("{api}/repos/{}", repository.project)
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
    comments: u32,
}

impl From<Issue> for Snapshot {
    fn from(issue: Issue) -> Snapshot {
        Snapshot { title: issue.title, state: issue.state.into(), updated: issue.updated_at, comments: issue.comments, checks: None }
    }
}

#[derive(Deserialize)]
struct Pull {
    title: String,
    state: Standing,
    merged_at: Option<Timestamp>,
    updated_at: Timestamp,
    comments: u32,
    review_comments: u32,
    head: Head,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
}

impl From<Pull> for Snapshot {
    fn from(pull: Pull) -> Snapshot {
        let state = if pull.merged_at.is_some() { State::Merged } else { pull.state.into() };
        Snapshot { title: pull.title, state, updated: pull.updated_at, comments: pull.comments + pull.review_comments, checks: None }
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
                "updated_at": "2026-11-22T16:13:03Z", "comments": 3, "review_comments": 3, "head": {"sha": "a"}}"#,
        )
        .unwrap();
        let snapshot = Snapshot::from(pull);
        assert_eq!((snapshot.state, snapshot.comments), (State::Merged, 6));
    }

    #[test]
    fn a_closed_pull_request_is_not_merged() {
        let pull: Pull = serde_json::from_str(
            r#"{"title": "t", "state": "closed", "merged_at": null,
                "updated_at": "2026-11-22T16:13:03Z", "comments": 0, "review_comments": 0, "head": {"sha": "a"}}"#,
        )
        .unwrap();
        assert_eq!(Snapshot::from(pull).state, State::Closed);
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
