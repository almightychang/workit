//! A Work watches issues and pull requests on a forge by their threads. What
//! the server sees of a thread is kept, and each look after the first adds
//! what changed, which outlives the server. What a forge says is given here
//! as the look's result would be, so no test reaches the web.

#[allow(dead_code)]
mod fixture;

use std::time::{Duration, Instant};

use fixture::{active_work, project, start, text};
use jiff::Timestamp;
use workit_core::watch::{Change, Checks, Snapshot, State};
use workit_core::inbox::RequiredAction;
use tempfile::TempDir;
use workit_core::{Actor, Agent, Status, Url, Work, WorkId};
use workit_server::watch::Seen;
use workit_server::{Action, Workit};

const THREAD: &str = "https://github.com/owner/name/pull/7";

fn with_work(dir: &TempDir, workit: &mut Workit) -> WorkId {
    let id = WorkId::new();
    let work = Work::new(project(dir, workit));
    workit.request(Action::CreateWork { id: id.clone(), work, text: text("") }).unwrap();
    id
}

fn seen(workit: &mut Workit, state: State, comments: u32) {
    let snapshot = Snapshot { title: "fix".into(), state, updated: Timestamp::UNIX_EPOCH, comments, checks: None };
    workit.request(Action::Observe { thread: THREAD.into(), snapshot }).unwrap();
}

#[test]
fn a_thread_is_watched_by_its_one_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = with_work(&dir, &mut workit);

    assert_eq!(workit.watch(id.clone(), &format!("{THREAD}/files#diff")).unwrap(), Url::from(THREAD));
    assert!(workit.load().unwrap().links.contains(&(id.clone(), THREAD.into())));
    assert!(workit.watch(id.clone(), "https://github.com/owner/name").is_err(), "a repository is no thread");
    assert!(workit.watch(WorkId::from("none"), THREAD).is_err());
}

#[test]
fn what_changed_is_kept_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = with_work(&dir, &mut workit);
    workit.watch(id.clone(), THREAD).unwrap();
    seen(&mut workit, State::Open, 0);
    assert!(workit.changes(&id).unwrap().is_empty(), "the first look only sets what later ones are told apart from");
    drop(workit);

    let mut workit = start(&dir);
    seen(&mut workit, State::Merged, 2);
    let changes: Vec<Change> = workit.changes(&id).unwrap().into_iter().map(|seen| seen.change).collect();
    assert_eq!(changes, [Change::State { from: State::Open, to: State::Merged }, Change::Comments { added: 2 }]);
}

#[test]
fn a_thread_no_work_watches_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = with_work(&dir, &mut workit);
    workit.watch(id.clone(), THREAD).unwrap();
    seen(&mut workit, State::Open, 0);

    workit.unwatch(id.clone(), THREAD).unwrap();
    let state = workit.load().unwrap();
    assert!(state.links.is_empty() && state.snapshots.is_empty());
    seen(&mut workit, State::Closed, 0);
    assert!(workit.load().unwrap().snapshots.is_empty(), "a look that ended after the thread was dropped is ignored");
    assert!(workit.unwatch(id, THREAD).is_err());
}

fn looked(workit: &mut Workit, state: State, checks: Option<Checks>) {
    let snapshot = Snapshot { title: "fix".into(), state, updated: Timestamp::UNIX_EPOCH, comments: 0, checks };
    workit.take_in(Seen { snapshots: vec![(THREAD.into(), snapshot)], ..Seen::default() }).unwrap();
}

/// The Work's pull request is at `THREAD`, and the Work waits for an answer on it.
fn sent_out(workit: &mut Workit, work: &WorkId) {
    workit.watch(work.clone(), THREAD).unwrap();
    let (_, text) = workit.text(work).unwrap();
    let reviewed = Work { status: Status::Outbound, ..workit.load().unwrap().works[work].clone() };
    workit.request(Action::Apply { actor: Actor::Outside, id: work.clone(), work: reviewed, text }).unwrap();
}

/// What the Work's agent was told, once its screen shows it.
fn told(workit: &Workit, work: &WorkId) -> String {
    let sandbox = workit.load().unwrap().running[&Agent::Work(work.clone())].clone();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let screen = workit.peek(&sandbox).unwrap().lines().join("\n");
        if screen.contains("told:") || Instant::now() > deadline {
            return screen;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn an_outbound_work_finishes_when_its_pull_request_merges_until_dismissed() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let id = with_work(&dir, &mut workit);
    sent_out(&mut workit, &id);
    looked(&mut workit, State::Open, None);
    looked(&mut workit, State::Merged, None);

    let state = workit.load().unwrap();
    assert_eq!(state.works[&id].status, Status::Done);
    assert_eq!(state.inbox[&id].action, RequiredAction::Ack);
    let versions = workit.versions(&id).unwrap();
    let [.., sent, done] = versions.as_slice() else { panic!("finishing is a revision") };
    assert_eq!((sent.work.status, done.work.status), (Status::Outbound, Status::Done));
    assert_eq!(done.text, sent.text, "finishing keeps the text");
    workit.dismiss(id.clone()).unwrap();
    assert!(workit.load().unwrap().inbox.is_empty());
}

#[test]
fn failed_ci_puts_the_work_back_in_processing_and_starts_its_agent_on_the_news() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (mut workit, id) = active_work(&dir);
    sent_out(&mut workit, &id);
    looked(&mut workit, State::Open, Some(Checks::Pending));
    looked(&mut workit, State::Open, Some(Checks::Passed));
    assert!(workit.load().unwrap().running.is_empty(), "passing CI asks nothing");

    looked(&mut workit, State::Open, Some(Checks::Failed));
    assert_eq!(workit.load().unwrap().works[&id].status, Status::Processing, "the answer is the agent's to work on");
    let screen = told(&workit, &id);
    assert!(screen.contains(&format!("{THREAD}: CI failed")), "{screen}");
    let failed = Change::Checks { from: Some(Checks::Passed), to: Some(Checks::Failed) };
    assert_eq!(workit.load().unwrap().inbox[&id].updates, [(Url::from(THREAD), failed)], "a person is to see what the agent was told");
}

#[test]
fn uncommitted_work_keeps_a_merged_work_open_for_its_agent() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (mut workit, id) = active_work(&dir);
    std::fs::write(dir.path().join("home/workspaces").join(id.to_string()).join("left"), "").unwrap();
    sent_out(&mut workit, &id);
    looked(&mut workit, State::Open, None);
    looked(&mut workit, State::Merged, None);

    assert_ne!(workit.load().unwrap().works[&id].status, Status::Done);
    let screen = told(&workit, &id);
    assert!(screen.contains(&format!("{THREAD}: merged")), "{screen}");
}
