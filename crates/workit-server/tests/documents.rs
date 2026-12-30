//! A Work's documents are kept in the database as last written, no more of
//! them than a Work keeps, and outlive its workspace.

#[allow(dead_code)]
mod fixture;

use tempfile::TempDir;
use workit_core::document::{MOST_PER_WORK, Reference};
use workit_core::{Actor, Status, Work, WorkId};
use workit_server::{Action, Workit};

fn put(workit: &mut Workit, document: &str, text: Option<&str>) -> Result<(), workit_server::Error> {
    let document: Reference = document.parse().unwrap();
    workit.request(Action::Document { actor: Actor::Outside, document, text: text.map(Into::into) })
}

fn names(workit: &Workit, id: &WorkId) -> Vec<String> {
    workit.documents(id).unwrap().iter().map(|document| document.name.to_string()).collect()
}

fn new_work(dir: &TempDir, workit: &mut Workit) -> WorkId {
    let id = WorkId::new();
    let work = Work::new(fixture::project(dir, workit));
    workit.request(Action::CreateWork { id: id.clone(), work, text: fixture::text("") }).unwrap();
    id
}

#[test]
fn a_document_holds_what_was_last_written_until_removed() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = fixture::start(&dir);
    let id = new_work(&dir, &mut workit);

    put(&mut workit, &format!("{id}/report.md"), Some("first")).unwrap();
    put(&mut workit, &format!("{id}/repro.sh"), Some("run")).unwrap();
    put(&mut workit, &format!("{id}/report.md"), Some("second")).unwrap();
    let documents = workit.documents(&id).unwrap();
    assert_eq!(names(&workit, &id), ["report.md", "repro.sh"]);
    assert_eq!(documents[0].text, "second");

    put(&mut workit, &format!("{id}/repro.sh"), None).unwrap();
    assert_eq!(names(&workit, &id), ["report.md"]);
    assert!(put(&mut workit, &format!("{id}/repro.sh"), None).is_err(), "nothing to remove");
    assert!(put(&mut workit, "nowork/report.md", Some("text")).is_err(), "no such Work");
}

#[test]
fn a_work_keeps_only_so_many_documents_and_the_one_too_many_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = fixture::start(&dir);
    let id = new_work(&dir, &mut workit);
    for at in 0..MOST_PER_WORK {
        put(&mut workit, &format!("{id}/{at}.log"), Some("line")).unwrap();
    }

    assert!(put(&mut workit, &format!("{id}/more.log"), Some("line")).is_err());
    assert_eq!(names(&workit, &id).len(), MOST_PER_WORK);
    put(&mut workit, &format!("{id}/0.log"), Some("rewritten")).unwrap();
}

#[test]
fn documents_outlive_the_workspace_and_a_finished_work_takes_none() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workit, id) = fixture::active_work(&dir);
    put(&mut workit, &format!("{id}/report.md"), Some("found")).unwrap();

    let (_, text) = workit.text(&id).unwrap();
    let done = Work { status: Status::Done, ..workit.load().unwrap().work(&id).unwrap().clone() };
    workit.request(Action::Apply { actor: Actor::Outside, id: id.clone(), work: done, text }).unwrap();

    assert!(!workit.load().unwrap().workspaces.contains(&id));
    assert_eq!(workit.documents(&id).unwrap()[0].text, "found");
    assert!(put(&mut workit, &format!("{id}/late.md"), Some("text")).is_err(), "reopen it first");
}
