//! A Work's workspace is a worktree of its project's clone: it starts from
//! the remote, its branch outlives it, and a Work opened again soon after
//! it was released takes back its folder as it was.

#[allow(dead_code)]
mod fixture;

use std::time::Duration;

use fixture::{active_work, git, start, until_ended};
use workit_core::{Actor, Project, ProjectId, Status, WorkId};
use workit_server::{Action, Ended, Error, Workit};

fn finish(workit: &mut Workit, id: &WorkId, status: Status) {
    let mut work = workit.load().unwrap().works[id].clone();
    work.status = status;
    let (_, text) = workit.text(id).unwrap();
    workit.request(Action::Apply { actor: Actor::Outside, id: id.clone(), work, text }).unwrap();
}

#[test]
fn a_work_opened_again_soon_takes_back_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workit, id) = active_work(&dir);
    let workspace = dir.path().join("home/workspaces").join(id.to_string());
    assert_eq!(git(&workspace, &["branch", "--show-current"]), format!("workit/{id}"));

    git(&workspace, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
    std::fs::write(workspace.join("uncommitted"), "").unwrap();
    finish(&mut workit, &id, Status::Done);
    assert!(workit.load().unwrap().active().next().is_none());

    finish(&mut workit, &id, Status::Processing);
    workit.request(Action::OpenShell { sandbox: "x1".into(), work: id.clone() }).unwrap();
    assert_eq!(git(&workspace, &["log", "-1", "--format=%s"]), "work");
    assert!(workspace.join("uncommitted").exists(), "the folder waited to be deleted, so it came back as it was");
}

#[test]
fn a_workspace_left_from_before_a_restart_is_made_anew() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workit, id) = active_work(&dir);
    let workspace = dir.path().join("home/workspaces").join(id.to_string());
    git(&workspace, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
    std::fs::write(workspace.join("uncommitted"), "").unwrap();
    finish(&mut workit, &id, Status::Done);
    drop(workit);

    let mut workit = start(&dir);
    let deleted = until_ended(&mut workit, Duration::from_secs(10), |ended| matches!(ended, Ended::Deleted(workspace) if *workspace == id.workspace()).then_some(()));
    assert!(deleted.is_some(), "a folder left from before is deleted");
    assert!(!workspace.exists());
    finish(&mut workit, &id, Status::Processing);
    workit.request(Action::OpenShell { sandbox: "x1".into(), work: id.clone() }).unwrap();
    assert_eq!(git(&workspace, &["log", "-1", "--format=%s"]), "work");
    assert!(!workspace.join("uncommitted").exists(), "a folder left from before may be half deleted, so it is made from the branch");
}

#[test]
fn a_clone_the_database_never_recorded_is_collected() {
    let dir = tempfile::tempdir().unwrap();
    let (workit, _) = active_work(&dir);
    let crashed = dir.path().join("home/projects").join(ProjectId::new().to_string());
    std::fs::create_dir_all(crashed.join(".git")).unwrap();
    drop(workit);

    let workit = start(&dir);

    assert!(!crashed.exists(), "a clone made before a crash, never committed, is garbage");
    let known = workit.load().unwrap().projects.keys().map(|project| dir.path().join("home/projects").join(project.to_string())).collect::<Vec<_>>();
    assert!(known.iter().all(|clone| clone.exists()));
}

#[test]
fn a_failed_clone_adds_no_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let missing = dir.path().join("missing");
    let repo = Project { name: "repo".parse().unwrap(), url: missing.to_str().unwrap().into() };
    let outcome = workit.request(Action::AddProject { id: ProjectId::new(), project: repo });
    assert!(matches!(outcome, Err(Error::Git { .. })), "{outcome:?}");
    assert!(workit.load().unwrap().projects.is_empty());
}

#[test]
fn uncommitted_changes_refuse_the_release_until_committed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workit, id) = active_work(&dir);
    let workspace = dir.path().join("home/workspaces").join(id.to_string());
    std::fs::write(workspace.join("notes"), "draft").unwrap();
    assert!(matches!(workit.release(id.clone()), Err(Error::Refused(_))));

    git(&workspace, &["add", "notes"]);
    git(&workspace, &["commit", "--quiet", "-m", "notes"]);
    workit.release(id.clone()).unwrap();
    assert!(!workit.load().unwrap().is_active(&id));
}
