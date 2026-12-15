//! Every change to a Work is kept as a version, so a change another one
//! overwrote can still be read and set again.

#[allow(dead_code)]
mod fixture;

use fixture::start;
use jiff::civil::date;
use workit_core::{Actor, Status, Work, WorkId, work};
use workit_server::store::Text;
use workit_server::Workit;

fn text(body: &str) -> Text {
    Text { title: "title".into(), created: date(2026, 12, 1), body: body.into() }
}

fn apply(workit: &mut Workit, id: &WorkId, status: Status, body: &str) {
    let changed = Work { status, ..Work::default() };
    workit.request_with_text(id, &text(body), |state| work::apply(state, &Actor::Outside, id.clone(), changed)).unwrap();
}

#[test]
fn every_change_is_kept_and_the_latest_is_current() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = WorkId::new();
    workit.request_with_text(&id, &text("first"), |state| work::create(state, id.clone(), Work::default())).unwrap();
    apply(&mut workit, &id, Status::InProgress, "second");
    apply(&mut workit, &id, Status::ToDo, "third");

    let versions = workit.versions(&id).unwrap();
    let kept: Vec<_> = versions.iter().map(|v| (v.revision, v.work.status, v.text.body.as_str())).collect();
    assert_eq!(kept, [(1, Status::Backlog, "first"), (2, Status::InProgress, "second"), (3, Status::ToDo, "third")]);
    assert_eq!(workit.text(&id).unwrap(), (3, text("third")));
    assert_eq!(workit.load().unwrap().works[&id], versions[2].work);
}

#[test]
fn the_screens_list_the_most_recently_changed_work_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let [older, newer] = [WorkId::new(), WorkId::new()];
    for id in [&older, &newer] {
        workit.request_with_text(id, &text("new"), |state| work::create(state, id.clone(), Work::default())).unwrap();
    }
    apply(&mut workit, &older, Status::ToDo, "changed last");

    let order: Vec<String> = workit.overview().unwrap().works.into_iter().map(|line| line.id).collect();
    assert_eq!(order, [older.to_string(), newer.to_string()]);
}
