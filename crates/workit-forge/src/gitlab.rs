//! GitLab's REST API, https://docs.gitlab.com/api/rest/. A merge request is
//! a pull request here. GitLab answers an ETag with 304 as GitHub does, but
//! counts the 304 against its rate limit.

use jiff::Timestamp;
use serde::Deserialize;
use workit_core::watch::{Snapshot, State};

use crate::Error;
use crate::address::{Kind, Repository, Thread};
use crate::http::{Auth, Etag, Http};

pub fn get(http: &Http, thread: &Thread, auth: Option<&Auth>, etag: Option<&Etag>) -> Result<Option<(Snapshot, Option<Etag>)>, Error> {
    let url = format!("{}/{}/{}", project(&thread.repository), collection(thread.kind), thread.number);
    let found = http.get::<Found>(&url, auth, etag)?;
    Ok(found.map(|(found, etag)| (found.into(), etag)))
}

/// The merge requests made from the branch.
pub fn pull_requests(http: &Http, repository: &Repository, branch: &str, auth: Option<&Auth>) -> Result<Vec<Thread>, Error> {
    list(http, repository, Kind::PullRequest, &[("source_branch", branch), ("state", "all")], auth)
}

pub fn changed_since(http: &Http, repository: &Repository, since: Timestamp, auth: Option<&Auth>) -> Result<Vec<Thread>, Error> {
    let since = since.to_string();
    let query = [("updated_after", since.as_str()), ("state", "all")];
    let mut threads = list(http, repository, Kind::Issue, &query, auth)?;
    threads.extend(list(http, repository, Kind::PullRequest, &query, auth)?);
    Ok(threads)
}

/// The token `glab` reads from `GITLAB_TOKEN`, sent only to the host
/// `GITLAB_HOST` names, gitlab.com by default, as `glab` does; another
/// host is asked without one, which reads public projects.
pub fn auth(host: &str) -> Option<Auth> {
    let trusted = std::env::var("GITLAB_HOST").unwrap_or_else(|_| "gitlab.com".to_owned());
    let trusted = trusted.trim_start_matches("https://").trim_end_matches('/');
    let token = std::env::var("GITLAB_TOKEN").ok().filter(|token| !token.is_empty() && host == trusted)?;
    Some(Auth { header: "PRIVATE-TOKEN", value: token })
}

fn list(http: &Http, repository: &Repository, kind: Kind, query: &[(&str, &str)], auth: Option<&Auth>) -> Result<Vec<Thread>, Error> {
    let listed: Vec<Listed> = http.list(&format!("{}/{}", project(repository), collection(kind)), query, auth)?;
    Ok(listed.into_iter().map(|listed| Thread { repository: repository.clone(), kind, number: listed.iid }).collect())
}

fn project(repository: &Repository) -> String {
    format!("https://{}/api/v4/projects/{}", repository.host, repository.project.replace('/', "%2F"))
}

fn collection(kind: Kind) -> &'static str {
    match kind {
        Kind::Issue => "issues",
        Kind::PullRequest => "merge_requests",
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Standing {
    Opened,
    Closed,
    Merged,
    /// Short-lived, while a merge request is being merged.
    Locked,
}

/// An issue or a merge request, which GitLab describes alike.
#[derive(Deserialize)]
struct Found {
    title: String,
    state: Standing,
    updated_at: Timestamp,
    user_notes_count: u32,
}

impl From<Found> for Snapshot {
    fn from(found: Found) -> Snapshot {
        let state = match found.state {
            Standing::Opened | Standing::Locked => State::Open,
            Standing::Closed => State::Closed,
            Standing::Merged => State::Merged,
        };
        Snapshot { title: found.title, state, updated: found.updated_at, comments: found.user_notes_count, checks: None }
    }
}

#[derive(Deserialize)]
struct Listed {
    iid: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_merge_request_is_still_open() {
        let found: Found = serde_json::from_str(
            r#"{"title": "t", "state": "locked", "updated_at": "2026-12-15T08:22:24.926Z", "user_notes_count": 4}"#,
        )
        .unwrap();
        let snapshot = Snapshot::from(found);
        assert_eq!((snapshot.state, snapshot.comments), (State::Open, 4));
    }
}
