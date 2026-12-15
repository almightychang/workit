//! GitHub's REST API, https://docs.github.com/en/rest. A pull request is an
//! issue too, so the list of issues holds both.

use std::process::Command;

use jiff::Timestamp;
use serde::Deserialize;
use serde::de::IgnoredAny;
use workit_core::watch::{Snapshot, State};

use crate::Error;
use crate::address::{Kind, Repository, Thread};
use crate::http::{Auth, Etag, Http};

pub fn get(http: &Http, thread: &Thread, auth: Option<&Auth>, etag: Option<&Etag>) -> Result<Option<(Snapshot, Option<Etag>)>, Error> {
    let repos = repos(&thread.repository);
    Ok(match thread.kind {
        Kind::Issue => http.get::<Issue>(&format!("{repos}/issues/{}", thread.number), auth, etag)?.map(snapshot),
        Kind::PullRequest => http.get::<Pull>(&format!("{repos}/pulls/{}", thread.number), auth, etag)?.map(snapshot),
    })
}

/// The pull requests made from the repository's own branch.
pub fn pull_requests(http: &Http, repository: &Repository, branch: &str, auth: Option<&Auth>) -> Result<Vec<Thread>, Error> {
    let owner = repository.project.split('/').next().unwrap_or_default();
    let head = format!("{owner}:{branch}");
    let pulls: Vec<Listed> = http.list(&format!("{}/pulls", repos(repository)), &[("head", &head), ("state", "all")], auth)?;
    Ok(pulls.into_iter().map(|pull| thread(repository, Kind::PullRequest, pull.number)).collect())
}

pub fn changed_since(http: &Http, repository: &Repository, since: Timestamp, auth: Option<&Auth>) -> Result<Vec<Thread>, Error> {
    let since = since.to_string();
    let issues: Vec<Listed> = http.list(&format!("{}/issues", repos(repository)), &[("since", &since), ("state", "all")], auth)?;
    let kind = |issue: &Listed| if issue.pull_request.is_some() { Kind::PullRequest } else { Kind::Issue };
    Ok(issues.iter().map(|issue| thread(repository, kind(issue), issue.number)).collect())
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

fn thread(repository: &Repository, kind: Kind, number: u64) -> Thread {
    Thread { repository: repository.clone(), kind, number }
}

fn snapshot<T: Into<Snapshot>>((found, etag): (T, Option<Etag>)) -> (Snapshot, Option<Etag>) {
    (found.into(), etag)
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
    pull_request: Option<IgnoredAny>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merged_pull_request_is_merged_whatever_its_state() {
        let pull: Pull = serde_json::from_str(
            r#"{"title": "t", "state": "closed", "merged_at": "2024-04-29T16:15:49Z",
                "updated_at": "2026-11-22T16:13:03Z", "comments": 3, "review_comments": 3}"#,
        )
        .unwrap();
        let snapshot = Snapshot::from(pull);
        assert_eq!((snapshot.state, snapshot.comments), (State::Merged, 6));
    }

    #[test]
    fn a_closed_pull_request_is_not_merged() {
        let pull: Pull = serde_json::from_str(
            r#"{"title": "t", "state": "closed", "merged_at": null,
                "updated_at": "2026-11-22T16:13:03Z", "comments": 0, "review_comments": 0}"#,
        )
        .unwrap();
        assert_eq!(Snapshot::from(pull).state, State::Closed);
    }
}
