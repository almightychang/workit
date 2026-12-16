//! GitLab's REST API, https://docs.gitlab.com/api/rest/. A merge request is
//! a pull request here. GitLab answers an ETag with 304 as GitHub does, but
//! counts the 304 against its rate limit. A merge request carries its
//! latest pipeline, so its ETag covers its CI too. What people wrote on a
//! thread is counted from its notes, leaving out the token's owner's and
//! GitLab's own; notes need a token, even on a public project, so without
//! one every person's are counted.

use jiff::Timestamp;
use serde::Deserialize;
use workit_core::watch::{Checks, Snapshot, State};

use crate::{Asked, Error, Memo, by_others, unchanged};
use crate::address::{Kind, Repository, Thread};
use crate::http::{Auth, Http};

/// Asks thread by thread, then branch by branch, until the host asks to
/// wait.
pub fn look<T, B>(http: &Http, auth: Option<&Auth>, asked: Asked<T, B>, found: &mut crate::Found<T, B>) {
    for (key, thread, last) in asked.threads {
        match get(http, &thread, auth, last.as_ref()) {
            Ok(memo) => found.threads.push((key, memo)),
            Err(error) => {
                if found.note(error) {
                    return;
                }
            }
        }
    }
    for (key, repository, branch) in asked.branches {
        match pull_requests(http, &repository, &branch, auth) {
            Ok(pulls) => found.branches.push((key, pulls)),
            Err(error) => {
                if found.note(error) {
                    return;
                }
            }
        }
    }
}

fn get(http: &Http, thread: &Thread, auth: Option<&Auth>, last: Option<&Memo>) -> Result<Memo, Error> {
    let url = format!("{}/{}/{}", project(&thread.repository), collection(thread.kind), thread.number);
    match http.get::<Found>(&url, auth, last)? {
        Some((found, etag)) => {
            let mut snapshot = Snapshot::from(found);
            if auth.is_some() {
                let notes: Vec<Note> = http.list(&format!("{url}/notes"), &[], auth)?;
                let people = notes.iter().filter(|note| !note.system);
                snapshot.comments = by_others(auth, people.map(|note| Some(note.author.username.as_str())));
            }
            Ok(Memo { snapshot, etag })
        }
        None => unchanged(last, &url),
    }
}

/// The merge requests made from the branch.
fn pull_requests(http: &Http, repository: &Repository, branch: &str, auth: Option<&Auth>) -> Result<Vec<Thread>, Error> {
    let url = format!("{}/merge_requests", project(repository));
    let listed: Vec<Listed> = http.list(&url, &[("source_branch", branch), ("state", "all")], auth)?;
    Ok(listed.into_iter().map(|listed| Thread { repository: repository.clone(), kind: Kind::PullRequest, number: listed.iid }).collect())
}

/// The token for the host, and whose it is; a host other than the one
/// it is for is asked without one, which reads public projects.
pub fn auth(http: &Http, host: &str) -> Option<Auth> {
    let (_, token) = token().filter(|(trusted, _)| trusted == host)?;
    let mut auth = Auth { header: "PRIVATE-TOKEN", value: token, owner: None };
    auth.owner = http.fetch::<User>(&format!("https://{host}/api/v4/user"), Some(&auth)).ok().map(|user| user.username);
    Some(auth)
}

/// The token `glab` reads from `GITLAB_TOKEN`, and the one host it is sent
/// to, as `glab` does: the one `GITLAB_HOST` names, gitlab.com by default.
pub fn token() -> Option<(String, String)> {
    let host = std::env::var("GITLAB_HOST").unwrap_or_else(|_| "gitlab.com".to_owned());
    let host = host.trim_start_matches("https://").trim_end_matches('/').to_owned();
    let token = std::env::var("GITLAB_TOKEN").ok().filter(|token| !token.is_empty())?;
    Some((host, token))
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

/// A comment a person wrote, or one GitLab wrote of what happened.
#[derive(Deserialize)]
struct Note {
    system: bool,
    author: User,
}

#[derive(Deserialize)]
struct User {
    username: String,
}

/// An issue or a merge request, which GitLab describes alike; only a merge
/// request has a pipeline.
#[derive(Deserialize)]
struct Found {
    title: String,
    state: Standing,
    updated_at: Timestamp,
    user_notes_count: u32,
    head_pipeline: Option<Pipeline>,
}

#[derive(Deserialize)]
struct Pipeline {
    status: Run,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Run {
    Success,
    /// Its jobs were skipped, as by a rule.
    Skipped,
    /// What runs by itself passed; what is left waits for a person.
    Manual,
    Failed,
    Canceled,
    /// Created, waiting, preparing, pending, running, scheduled, or a
    /// status GitLab adds later.
    #[serde(other)]
    Running,
}

impl From<Run> for Checks {
    fn from(run: Run) -> Checks {
        match run {
            Run::Success | Run::Skipped | Run::Manual => Checks::Passed,
            Run::Failed | Run::Canceled => Checks::Failed,
            Run::Running => Checks::Pending,
        }
    }
}

impl From<Found> for Snapshot {
    fn from(found: Found) -> Snapshot {
        let state = match found.state {
            Standing::Opened | Standing::Locked => State::Open,
            Standing::Closed => State::Closed,
            Standing::Merged => State::Merged,
        };
        let checks = found.head_pipeline.map(|pipeline| pipeline.status.into());
        Snapshot { title: found.title, state, updated: found.updated_at, comments: found.user_notes_count, checks }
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
        assert_eq!((snapshot.state, snapshot.comments, snapshot.checks), (State::Open, 4, None));
    }

    #[test]
    fn a_pipeline_passed_failed_or_still_runs() {
        let checks = |status: &str| {
            let json = format!(r#"{{"title": "t", "state": "opened", "updated_at": "2026-12-15T08:22:24Z", "user_notes_count": 0, "head_pipeline": {{"status": "{status}"}}}}"#);
            Snapshot::from(serde_json::from_str::<Found>(&json).unwrap()).checks
        };
        assert_eq!(checks("success"), Some(Checks::Passed));
        assert_eq!(checks("manual"), Some(Checks::Passed));
        assert_eq!(checks("canceled"), Some(Checks::Failed));
        assert_eq!(checks("waiting_for_resource"), Some(Checks::Pending));
    }
}
