//! A Work watches issues and pull requests on a forge by their pages. What
//! the server sees of a page is kept, and each look after the first adds
//! what changed, which outlives the server. What a forge says is given here
//! as the look's result would be, so no test reaches the web.

#[allow(dead_code)]
mod fixture;

use fixture::{start, text};
use jiff::Timestamp;
use workit_core::watch::{Change, Snapshot, State};
use workit_core::{Url, Work, WorkId};
use workit_server::{Action, Workit};

const PAGE: &str = "https://github.com/owner/name/pull/7";

fn with_work(workit: &mut Workit) -> WorkId {
    let id = WorkId::new();
    workit.request(Action::CreateWork { id: id.clone(), work: Work::default(), text: text("") }).unwrap();
    id
}

fn seen(workit: &mut Workit, state: State, comments: u32) {
    let snapshot = Snapshot { title: "fix".into(), state, updated: Timestamp::UNIX_EPOCH, comments, checks: None };
    workit.request(Action::Observe { page: PAGE.into(), snapshot }).unwrap();
}

#[test]
fn a_page_is_watched_by_its_one_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = with_work(&mut workit);

    assert_eq!(workit.watch(id.clone(), &format!("{PAGE}/files#diff")).unwrap(), Url::from(PAGE));
    assert!(workit.load().unwrap().links.contains(&(id.clone(), PAGE.into())));
    assert!(workit.watch(id.clone(), "https://github.com/owner/name").is_err(), "a repository is no thread");
    assert!(workit.watch(WorkId::from("none"), PAGE).is_err());
}

#[test]
fn what_changed_is_kept_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = with_work(&mut workit);
    workit.watch(id.clone(), PAGE).unwrap();
    seen(&mut workit, State::Open, 0);
    assert!(workit.changes(&id).unwrap().is_empty(), "the first look only sets what later ones are told apart from");
    drop(workit);

    let mut workit = start(&dir);
    seen(&mut workit, State::Merged, 2);
    let changes: Vec<Change> = workit.changes(&id).unwrap().into_iter().map(|seen| seen.change).collect();
    assert_eq!(changes, [Change::State { from: State::Open, to: State::Merged }, Change::Comments { added: 2 }]);
}

#[test]
fn a_page_no_work_watches_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = with_work(&mut workit);
    workit.watch(id.clone(), PAGE).unwrap();
    seen(&mut workit, State::Open, 0);

    workit.unwatch(id.clone(), PAGE).unwrap();
    let state = workit.load().unwrap();
    assert!(state.links.is_empty() && state.snapshots.is_empty());
    seen(&mut workit, State::Closed, 0);
    assert!(workit.load().unwrap().snapshots.is_empty(), "a look that ended after the page was dropped is ignored");
    assert!(workit.unwatch(id, PAGE).is_err());
}
