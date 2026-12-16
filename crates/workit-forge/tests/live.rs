//! Asks the real GitHub and GitLab, so it is left out unless asked for:
//! `cargo test -p workit-forge -- --ignored`. GitHub is asked with the
//! token `gh` holds; GitLab reads public projects without one.

use workit_core::watch::{Snapshot, State};
use workit_forge::{Error, Forge, Memo, Repository, Thread};

fn thread(url: &str) -> Thread {
    url.parse().unwrap()
}

fn repository(url: &str) -> Repository {
    url.parse().unwrap()
}

/// What the thread is, read after `last`.
fn read(forge: &Forge, thread: &Thread, last: Option<Memo>) -> Memo {
    let found = forge.look(vec![((), thread.clone(), last)], Vec::<((), Repository, String)>::new());
    assert!(found.failed.is_empty(), "{:?}", found.failed);
    found.threads.into_iter().next().map(|((), memo)| memo).unwrap()
}

/// Reads the thread, then asks again with what it was read as, and finds
/// it the same.
fn read_twice(thread: &Thread) -> Snapshot {
    let forge = Forge::new();
    let first = read(&forge, thread, None);
    let again = read(&forge, thread, Some(first.clone()));
    assert_eq!(again.snapshot(), first.snapshot(), "{thread} unchanged");
    first.snapshot().clone()
}

/// The pull requests made from the repository's branch.
fn pull_requests(repository: Repository, branch: &str) -> Vec<Thread> {
    let found = Forge::new().look(Vec::<((), Thread, Option<Memo>)>::new(), vec![((), repository, branch.to_owned())]);
    assert!(found.failed.is_empty(), "{:?}", found.failed);
    found.branches.into_iter().flat_map(|((), pulls)| pulls).collect()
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
fn github_every_comment_counts_past_the_first_page() {
    let snapshot = read_twice(&thread("https://github.com/NVIDIA/TensorRT-LLM/pull/14668"));
    assert!(snapshot.comments > 100, "{}", snapshot.comments);
}

#[test]
#[ignore]
fn github_pull_requests_of_a_branch() {
    let found = pull_requests(repository("git@github.com:almightychang/workit.git"), "workit/gvqjfq");
    assert_eq!(found, [thread("https://github.com/almightychang/workit/pull/2")]);
}

#[test]
#[ignore]
fn github_pull_requests_of_a_forks_branch() {
    let found = pull_requests(repository("https://github.com/NVIDIA/cudnn-frontend"), "sm120-decode-roofline");
    assert_eq!(found, [thread("https://github.com/NVIDIA/cudnn-frontend/pull/3560")]);
}

#[test]
#[ignore]
fn github_a_repository_that_takes_no_pull_requests_has_none() {
    assert_eq!(pull_requests(repository("https://github.com/almightychang/agent-issue-tracker"), "workit/98m1fc"), []);
}

#[test]
#[ignore]
fn github_a_missing_thread_is_an_error() {
    let missing = thread("https://github.com/cli/cli/pull/999999999");
    let found = Forge::new().look(vec![((), missing, None)], Vec::<((), Repository, String)>::new());
    assert!(found.threads.is_empty());
    assert!(matches!(found.failed.as_slice(), [Error::Query { .. }]), "{:?}", found.failed);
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
    let found = pull_requests(repository, "8783-glab-analytics-chart-rendering");
    assert_eq!(found, [thread("https://gitlab.com/gitlab-org/cli/-/merge_requests/4755")]);
}
