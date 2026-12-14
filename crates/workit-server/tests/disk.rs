//! A Work's workspace is a worktree of its project's clone: it starts from
//! the remote, its folder is collected once it is released, its branch
//! outlives it, and launching again resumes from that branch.

mod fixture;

use fixture::{active_work, git};
use workit_server::domain::{Actor, Status, WorkId};
use workit_server::{Error, Workit};

fn finish(workit: &mut Workit, id: WorkId, status: Status) {
    let mut ticket = workit.load().unwrap().db().works.ticket(id).unwrap().clone();
    ticket.status = status;
    workit.request(|server| server.apply(&Actor::Outside, id, ticket)).unwrap();
}

#[test]
fn released_work_keeps_its_branch_and_resumes_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workit, id) = active_work(&dir);
    let workspace = dir.path().join("home/workspaces").join(id.to_string());
    assert_eq!(git(&workspace, &["branch", "--show-current"]), format!("workit/{id}"));

    git(&workspace, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
    assert!(workit.collect_garbage().unwrap().is_empty());
    assert!(workspace.exists());
    finish(&mut workit, id, Status::Done);
    assert!(workit.load().unwrap().host().workspaces.is_empty());
    assert!(workit.collect_garbage().unwrap().is_empty());
    assert!(!workspace.exists());

    finish(&mut workit, id, Status::InProgress);
    workit.request(|server| server.create_workspace(id)).unwrap();
    assert_eq!(git(&workspace, &["log", "-1", "--format=%s"]), "work");
}

#[test]
fn a_failed_clone_adds_no_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = Workit::start(dir.path().join("home"), 2, vec!["sh".into()]).unwrap();
    let missing = dir.path().join("missing");
    let project = "owner/repo".parse().unwrap();
    let outcome = workit.request(|server| server.add_project(project, missing.to_str().unwrap().into()));
    assert!(matches!(outcome, Err(Error::Git { .. })), "{outcome:?}");
    assert!(workit.load().unwrap().db().projects.is_empty());
}
