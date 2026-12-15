//! Asks the real GitHub and GitLab, so it is left out unless asked for:
//! `cargo test -p workit-forge -- --ignored`. GitHub is asked with the
//! token `gh` holds; GitLab reads public projects without one.

use workit_core::watch::{Snapshot, State};
use workit_forge::{Error, Forge, Repository, Thread};

fn thread(url: &str) -> Thread {
    url.parse().unwrap()
}

fn repository(url: &str) -> Repository {
    url.parse().unwrap()
}

/// Reads the thread, then asks again with what it was read as, and finds
/// it the same.
fn read_twice(thread: &Thread) -> Snapshot {
    let forge = Forge::new();
    let first = forge.get(thread, None).unwrap();
    let again = forge.get(thread, Some(&first)).unwrap();
    assert_eq!(again.snapshot(), first.snapshot(), "{thread} unchanged");
    first.snapshot().clone()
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
fn github_a_missing_thread_is_an_error() {
    let missing = Forge::new().get(&thread("https://github.com/cli/cli/pull/999999999"), None);
    assert!(matches!(missing, Err(Error::Status { status: 404, .. })), "{:?}", missing.err());
}

#[test]
#[ignore]
fn gitlab_a_merge_request_and_its_pipeline() {
    let snapshot = read_twice(&thread("https://gitlab.com/gitlab-org/cli/-/merge_requests/4755"));
    assert!(!snapshot.title.is_empty());
    assert!(snapshot.checks.is_some());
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
