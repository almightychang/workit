//! Every change to a Work is kept as a version, so a change another one
//! overwrote can still be read and set again.

#[allow(dead_code)]
mod fixture;

use fixture::{project, start, text};
use workit_core::{Actor, Relation, Status, Work, WorkId};
use workit_protocol::Edit;
use workit_server::store::Text;
use workit_server::{Action, Workit};

fn apply(workit: &mut Workit, id: &WorkId, status: Status, body: &str) {
    let changed = Work { status, ..workit.load().unwrap().works[id].clone() };
    workit.request(Action::Apply { actor: Actor::Outside, id: id.clone(), work: changed, text: text(body) }).unwrap();
}

#[test]
fn every_change_is_kept_and_the_latest_is_current() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = WorkId::new();
    let work = Work::new(project(&dir, &mut workit));
    workit.request(Action::CreateWork { id: id.clone(), work, text: text("first") }).unwrap();
    apply(&mut workit, &id, Status::Processing, "second");
    apply(&mut workit, &id, Status::Queued, "third");

    let versions = workit.versions(&id).unwrap();
    let kept: Vec<_> = versions.iter().map(|v| (v.revision, v.work.status, v.text.body.as_str())).collect();
    assert_eq!(kept, [(1, Status::Inbound, "first"), (2, Status::Processing, "second"), (3, Status::Queued, "third")]);
    assert_eq!(workit.text(&id).unwrap(), (3, text("third")));
    assert_eq!(workit.load().unwrap().works[&id], versions[2].work);
}

#[test]
fn the_screens_list_the_most_recently_changed_work_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let [older, newer] = [WorkId::new(), WorkId::new()];
    let project = project(&dir, &mut workit);
    for id in [&older, &newer] {
        workit.request(Action::CreateWork { id: id.clone(), work: Work::new(project.clone()), text: text("new") }).unwrap();
    }
    apply(&mut workit, &older, Status::Queued, "changed last");

    let order: Vec<String> = workit.overview().unwrap().works.into_iter().map(|line| line.id).collect();
    assert_eq!(order, [older.to_string(), newer.to_string()]);
}

#[test]
fn an_edit_sets_what_it_gives_and_keeps_the_rest_or_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let [id, blocker] = [WorkId::new(), WorkId::new()];
    let project = project(&dir, &mut workit);
    for id in [&id, &blocker] {
        workit.request(Action::CreateWork { id: id.clone(), work: Work::new(project.clone()), text: text("brief") }).unwrap();
    }
    let mut edit = |edit| workit.edit(Actor::Outside, id.clone(), edit).map_err(|error| error.to_string());

    edit(Edit { blocked_by: Some(vec![blocker.to_string()]), ..Edit::default() }).unwrap();
    edit(Edit { status: Some(Status::Queued), title: Some("renamed".into()), ..Edit::default() }).unwrap();
    assert_eq!(edit(Edit { title: Some("two\nlines".into()), ..Edit::default() }), Err("a title is one line".into()));
    assert_eq!(edit(Edit { project: Some("other".into()), ..Edit::default() }), Err("no project named other".into()));

    let work = workit.load().unwrap().works[&id].clone();
    assert_eq!((work.status, work.relations), (Status::Queued, [Relation::BlockedBy(blocker)].into()));
    assert_eq!(workit.text(&id).unwrap(), (3, Text { title: "renamed".into(), ..text("brief") }));
}
