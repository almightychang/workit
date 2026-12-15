//! Asks the real GitHub and GitLab, so it is left out unless asked for:
//! `cargo test -p workit-forge -- --ignored`. GitHub is asked with the
//! token `gh` holds; GitLab reads public projects without one.

use jiff::{SignedDuration, Timestamp};
use workit_core::watch::State;
use workit_forge::{Error, Fetched, Forge, Kind, Repository, Thread};

fn thread(url: &str) -> Thread {
    url.parse().unwrap()
}

fn repository(url: &str) -> Repository {
    url.parse().unwrap()
}

/// Long enough ago that a busy repository changed more than one page of
/// threads since.
fn two_months_ago() -> Timestamp {
    Timestamp::now() - SignedDuration::from_hours(24 * 60)
}

/// More than the 100 a page holds, so the pages were followed.
const PAGES: usize = 100;

/// Reads the thread, then asks again with its ETag and is told nothing changed.
fn read_twice(thread: &Thread) -> workit_core::watch::Snapshot {
    let forge = Forge::new();
    let Fetched::Changed { snapshot, etag } = forge.get(thread, None).unwrap() else { panic!("first read of {thread}") };
    assert!(etag.is_some(), "{thread} has an ETag");
    assert!(matches!(forge.get(thread, etag.as_ref()).unwrap(), Fetched::Unchanged), "{thread} unchanged");
    snapshot
}

#[test]
#[ignore]
fn github_a_merged_pull_request() {
    let snapshot = read_twice(&thread("https://github.com/cli/cli/pull/9000"));
    assert_eq!(snapshot.state, State::Merged);
    assert!(snapshot.comments > 0);
}

#[test]
#[ignore]
fn github_an_issue_is_read_through_its_page() {
    let snapshot = read_twice(&thread("https://github.com/cli/cli/issues/8000"));
    assert!(!snapshot.title.is_empty());
}

#[test]
#[ignore]
fn github_pull_requests_of_a_branch() {
    let found = Forge::new().pull_requests(&repository("git@github.com:cli/cli.git"), "trunk").unwrap();
    assert!(found.contains(&thread("https://github.com/cli/cli/pull/7188")), "{found:?}");
}

#[test]
#[ignore]
fn github_what_changed_holds_issues_and_pull_requests() {
    let changed = Forge::new().changed_since(&repository("https://github.com/cli/cli"), two_months_ago()).unwrap();
    assert!(changed.len() > PAGES, "{}", changed.len());
    assert!(changed.iter().any(|thread| thread.kind == Kind::Issue), "{changed:?}");
    assert!(changed.iter().any(|thread| thread.kind == Kind::PullRequest), "{changed:?}");
}

#[test]
#[ignore]
fn github_a_missing_thread_is_an_error() {
    let missing = Forge::new().get(&thread("https://github.com/cli/cli/pull/999999999"), None);
    assert!(matches!(missing, Err(Error::Status { status: 404, .. })), "{:?}", missing.err());
}

#[test]
#[ignore]
fn gitlab_a_merge_request() {
    let snapshot = read_twice(&thread("https://gitlab.com/gitlab-org/cli/-/merge_requests/4755"));
    assert!(!snapshot.title.is_empty());
}

#[test]
#[ignore]
fn gitlab_an_issue_is_read_through_its_work_item_page() {
    let snapshot = read_twice(&thread("https://gitlab.com/gitlab-org/cli/-/work_items/8874"));
    assert_ne!(snapshot.state, State::Merged);
}

#[test]
#[ignore]
fn gitlab_merge_requests_of_a_branch() {
    let repository = repository("https://gitlab.com/gitlab-org/cli.git");
    let found = Forge::new().pull_requests(&repository, "8783-glab-analytics-chart-rendering").unwrap();
    assert_eq!(found, [thread("https://gitlab.com/gitlab-org/cli/-/merge_requests/4755")]);
}

#[test]
#[ignore]
fn gitlab_what_changed_holds_issues_and_merge_requests() {
    let changed = Forge::new().changed_since(&repository("git@gitlab.com:gitlab-org/cli.git"), two_months_ago()).unwrap();
    assert!(changed.len() > PAGES, "{}", changed.len());
    assert!(changed.iter().any(|thread| thread.kind == Kind::Issue), "{changed:?}");
    assert!(changed.iter().any(|thread| thread.kind == Kind::PullRequest), "{changed:?}");
}
