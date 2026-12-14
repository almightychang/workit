//! Every change to a Work is kept as a version: a change made from an older
//! revision is refused, and applying an old version again restores it.

#[allow(dead_code)]
mod fixture;

use fixture::start;
use jiff::civil::date;
use workit_core::{Actor, Status, Work, WorkId, work};
use workit_server::store::Text;
use workit_server::{Error, Workit};

fn text(body: &str) -> Text {
    Text { title: "title".into(), created: date(2026, 12, 1), body: body.into() }
}

fn apply(workit: &mut Workit, id: &WorkId, read_at: u32, status: Status, body: &str) -> Result<(), Error> {
    let changed = Work { status, ..Work::default() };
    workit.request_with_text(id, read_at, &text(body), |state| work::apply(state, &Actor::Outside, id.clone(), changed))
}

#[test]
fn a_change_from_an_old_revision_is_refused_and_an_old_version_restores() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = WorkId::new();
    workit.request_with_text(&id, 0, &text("first"), |state| work::create(state, id.clone(), Work::default())).unwrap();
    apply(&mut workit, &id, 1, Status::InProgress, "second").unwrap();

    let stale = apply(&mut workit, &id, 1, Status::Done, "lost");
    assert!(matches!(stale, Err(Error::Refused(_))), "{stale:?}");

    let first = workit.versions(&id).unwrap().remove(0);
    apply(&mut workit, &id, 2, first.work.status, &first.text.body).unwrap();
    let versions = workit.versions(&id).unwrap();
    assert_eq!(versions.iter().map(|version| version.revision).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!((&versions[2].work, &versions[2].text), (&versions[0].work, &versions[0].text));
    assert_eq!(workit.text(&id).unwrap(), (3, text("first")));
    assert_eq!(workit.load().unwrap().works[&id], versions[0].work);
}
