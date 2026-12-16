//! The issues and pull requests on a forge, GitHub or GitLab, that Works
//! watch: which Work watches which thread, what workit last saw of each, what
//! changed between two looks, and what to do about it. A GitLab merge
//! request is a pull request here.
//!
//! A Work under way whose threads are all through is done without asking
//! anyone, and a person is shown it until they dismiss it. CI that runs or
//! passes is only kept. Any other change goes to the Work's agent, which
//! looks into it and waits for a person; an outbound Work is back in
//! processing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::work::{self, Actor, Status};
use crate::{Refused, inbox, State as Workit, Url, WorkId, refused};

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub title: String,
    pub state: State,
    pub updated: Timestamp,
    /// What people wrote on it, review comments included.
    pub comments: u32,
    /// A pull request's CI on its latest commit; none for an issue, or
    /// before any check reports.
    pub checks: Option<Checks>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Open,
    Closed,
    /// Only a pull request merges.
    Merged,
}

impl State {
    pub const ALL: [State; 3] = [State::Open, State::Closed, State::Merged];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Checks {
    Pending,
    Passed,
    /// Any check failed, even while others still run.
    Failed,
}

impl Checks {
    pub const ALL: [Checks; 3] = [Checks::Pending, Checks::Passed, Checks::Failed];
}

/// What changed on a thread between two looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Change {
    State { from: State, to: State },
    Comments { added: u32 },
    Checks { from: Option<Checks>, to: Option<Checks> },
}

/// What a Work that watches threads is to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Its agent looks into a change, so a person finds it analyzed.
    Analyze { work: WorkId, thread: Url, change: Change },
    /// The Work is through with every thread: it is done, or, if it may not
    /// be yet, its agent looks into what just changed on them.
    Finish { work: WorkId, updates: Vec<(Url, Change)> },
}

/// The Work watches the thread from now on.
pub fn link(state: &mut Workit, work: WorkId, thread: Url) -> Result<(), Refused> {
    state.work(&work)?;
    state.links.insert((work, thread));
    Ok(())
}

/// The Work stops watching the thread; a thread no Work watches is forgotten.
pub fn unlink(state: &mut Workit, work: WorkId, thread: Url) -> Result<(), Refused> {
    if !state.links.remove(&(work.clone(), thread.clone())) {
        return Err(refused!("{work} does not watch {thread}"));
    }
    if !is_watched(state, &thread) {
        state.snapshots.remove(&thread);
    }
    Ok(())
}

fn is_watched(state: &Workit, thread: &Url) -> bool {
    state.links.iter().any(|(_, linked)| linked == thread)
}

/// Keeps what the thread is now, and says what changed since the last look.
/// The first look only sets what later ones are told apart from; a thread no
/// Work watches any more is ignored.
pub fn observe(state: &mut Workit, thread: Url, now: Snapshot) -> Vec<Change> {
    if !is_watched(state, &thread) {
        return Vec::new();
    }
    let changes = state.snapshots.get(&thread).map(|before| changes(before, &now)).unwrap_or_default();
    state.snapshots.insert(thread, now);
    changes
}

fn changes(before: &Snapshot, now: &Snapshot) -> Vec<Change> {
    let state = (before.state != now.state).then_some(Change::State { from: before.state, to: now.state });
    let comments = (now.comments > before.comments).then(|| Change::Comments { added: now.comments - before.comments });
    let checks = (before.checks != now.checks).then_some(Change::Checks { from: before.checks, to: now.checks });
    [state, comments, checks].into_iter().flatten().collect()
}

/// What the Works are to do now their threads went from `before` to
/// `after`: those through with every thread finish, as often as asked until
/// they are done; the others' agents look into what changed, the first look
/// at a thread being no news.
pub fn effects(before: &Workit, after: &Workit) -> Vec<Effect> {
    let unfinished: BTreeSet<&WorkId> = after.links.iter().map(|(work, _)| work).filter(|work| !after.is_finished(work)).collect();
    let mut effects = Vec::new();
    for work in unfinished {
        let updates = updates(before, after, work);
        if finishes(after, work) {
            effects.push(Effect::Finish { work: work.clone(), updates });
            continue;
        }
        let worth = updates.into_iter().filter(|(_, change)| !matches!(change, Change::Checks { to, .. } if *to != Some(Checks::Failed)));
        effects.extend(worth.map(|(thread, change)| Effect::Analyze { work: work.clone(), thread, change }));
    }
    effects
}

/// What changed on the threads the Work watches, each looked at before.
fn updates(before: &Workit, after: &Workit, work: &WorkId) -> Vec<(Url, Change)> {
    let threads = after.links.iter().filter(|(linked, _)| linked == work).map(|(_, thread)| thread);
    let seen = threads.filter_map(|thread| Some((thread, before.snapshots.get(thread)?, after.snapshots.get(thread)?)));
    seen.flat_map(|(thread, was, now)| changes(was, now).into_iter().map(|change| (thread.clone(), change))).collect()
}

/// Whether the Work under way is through with every thread it watches, as
/// last seen: none is open, and a pull request merged.
pub fn finishes(state: &Workit, work: &WorkId) -> bool {
    let threads = state.links.iter().filter(|(linked, _)| linked == work);
    let seen: Option<Vec<State>> = threads.map(|(_, thread)| state.snapshots.get(thread).map(|snapshot| snapshot.state)).collect();
    let through = seen.is_some_and(|states| states.contains(&State::Merged) && !states.contains(&State::Open));
    through && state.works.get(work).is_some_and(|work| matches!(work.status, Status::Processing | Status::Outbound))
}

/// Marks the Work done for its threads, and has it wait for a person to
/// see the pull requests that merged.
pub fn finish(state: &mut Workit, id: WorkId, now: Timestamp) -> Result<(), Refused> {
    if !finishes(state, &id) {
        return Err(refused!("{id} is not under way with every thread through"));
    }
    let mut done = state.work(&id)?.clone();
    done.status = Status::Done;
    work::apply(state, &Actor::System, id.clone(), done)?;
    let merged = state.links.iter().filter(|(work, thread)| *work == id && state.snapshots[thread].state == State::Merged);
    let updates = merged.map(|(_, thread)| (thread.clone(), Change::State { from: State::Open, to: State::Merged })).collect();
    inbox::finished(state, id, updates, now);
    Ok(())
}

/// The Work's agent is told what changed on its threads: an answer to what
/// the Work sent out puts it back in processing.
pub fn told(state: &mut Workit, work: WorkId, updates: Vec<(Url, Change)>, now: Timestamp) -> Result<(), Refused> {
    work::move_on(state, &work, &[Status::Outbound], Status::Processing)?;
    inbox::told(state, work, updates, now);
    Ok(())
}

/// What the Work's agent is told of the changes on the threads it watches,
/// as `state` stood before: what happened, that an outbound Work is back in
/// processing, and that it reports before it changes anything.
pub fn brief(state: &Workit, work: &WorkId, told: &[(Url, Change)]) -> String {
    let lines: Vec<String> = told.iter().map(|(thread, change)| format!("- {thread}: {}", news(change))).collect();
    let outbound = state.works.get(work).is_some_and(|work| work.status == Status::Outbound);
    let back = if outbound { "workit put your Work back in processing.\n" } else { "" };
    format!(
        "# workit: forge\n\n{}\n\n{back}Look into what this asks of your Work and report to a person; change nothing until they agree.",
        lines.join("\n")
    )
}

fn news(change: &Change) -> String {
    match change {
        Change::State { to: State::Merged, .. } => "merged".into(),
        Change::State { to: State::Closed, .. } => "closed".into(),
        Change::State { to: State::Open, .. } => "reopened".into(),
        Change::Comments { added: 1 } => "1 new comment".into(),
        Change::Comments { added } => format!("{added} new comments"),
        Change::Checks { to: Some(Checks::Failed), .. } => "CI failed".into(),
        Change::Checks { to, .. } => format!("CI {}", word(*to)),
    }
}

/// The threads to look at: those watched by an unfinished Work.
pub fn threads(state: &Workit) -> BTreeSet<Url> {
    state.links.iter().filter(|(work, _)| !state.is_finished(work)).map(|(_, thread)| thread.clone()).collect()
}

/// Where to look for pull requests made from an unfinished Work's branch:
/// its project's address.
pub fn branches(state: &Workit) -> BTreeMap<WorkId, Url> {
    let unfinished = state.works.iter().filter(|(_, work)| !work.status.is_finished());
    unfinished.filter_map(|(id, work)| Some((id.clone(), state.projects.get(work.project.as_ref()?)?.url.clone()))).collect()
}

macro_rules! words {
    ($type:ident { $($variant:ident = $word:literal),* }) => {
        impl fmt::Display for $type {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(match self { $($type::$variant => $word),* })
            }
        }

        impl FromStr for $type {
            type Err = Refused;

            fn from_str(word: &str) -> Result<$type, Refused> {
                match word {
                    $($word => Ok($type::$variant),)*
                    _ => Err(refused!("{word:?} is not a {}", stringify!($type))),
                }
            }
        }
    };
}

words!(State { Open = "open", Closed = "closed", Merged = "merged" });
words!(Checks { Pending = "pending", Passed = "passed", Failed = "failed" });

/// The checks as a word, `-` for none.
fn word(checks: Option<Checks>) -> String {
    checks.map_or("-".into(), |checks| checks.to_string())
}

impl fmt::Display for Change {
    /// One line, read back by `FromStr`: `state open merged`, `comments 3`,
    /// `checks pending failed`.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Change::State { from, to } => write!(f, "state {from} {to}"),
            Change::Comments { added } => write!(f, "comments {added}"),
            Change::Checks { from, to } => write!(f, "checks {} {}", word(*from), word(*to)),
        }
    }
}

impl FromStr for Change {
    type Err = Refused;

    fn from_str(line: &str) -> Result<Change, Refused> {
        let unreadable = || refused!("{line:?} is not a change");
        let checks = |word: &str| if word == "-" { Ok(None) } else { word.parse().map(Some) };
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["state", from, to] => Ok(Change::State { from: from.parse()?, to: to.parse()? }),
            ["comments", added] => Ok(Change::Comments { added: added.parse().map_err(|_| unreadable())? }),
            ["checks", from, to] => Ok(Change::Checks { from: checks(from)?, to: checks(to)? }),
            _ => Err(unreadable()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Project, ProjectId, Status, Work};

    const THREAD: &str = "https://github.com/owner/name/pull/1";

    fn snapshot(state: State, comments: u32, checks: Option<Checks>) -> Snapshot {
        Snapshot { title: "fix".into(), state, updated: Timestamp::UNIX_EPOCH, comments, checks }
    }

    fn with_work(id: &str, status: Status) -> Workit {
        let mut state = Workit::default();
        state.works.insert(id.into(), Work { status, ..Work::default() });
        state
    }

    #[test]
    fn the_first_look_changes_nothing_and_later_ones_say_what_did() {
        let mut state = with_work("a", Status::Processing);
        link(&mut state, "a".into(), THREAD.into()).unwrap();

        assert_eq!(observe(&mut state, THREAD.into(), snapshot(State::Open, 1, None)), []);
        let changes = observe(&mut state, THREAD.into(), snapshot(State::Merged, 3, Some(Checks::Passed)));
        assert_eq!(changes, [
            Change::State { from: State::Open, to: State::Merged },
            Change::Comments { added: 2 },
            Change::Checks { from: None, to: Some(Checks::Passed) },
        ]);
        assert_eq!(observe(&mut state, THREAD.into(), snapshot(State::Merged, 2, Some(Checks::Passed))), [], "a deleted comment is no news");
    }

    #[test]
    fn a_thread_no_work_watches_is_forgotten_and_ignored() {
        let mut state = with_work("a", Status::Processing);
        state.works.insert("b".into(), Work::default());
        link(&mut state, "a".into(), THREAD.into()).unwrap();
        link(&mut state, "b".into(), THREAD.into()).unwrap();
        observe(&mut state, THREAD.into(), snapshot(State::Open, 0, None));

        unlink(&mut state, "a".into(), THREAD.into()).unwrap();
        assert!(state.snapshots.contains_key(&Url::from(THREAD)), "b still watches it");
        unlink(&mut state, "b".into(), THREAD.into()).unwrap();
        assert!(state.snapshots.is_empty());
        assert_eq!(observe(&mut state, THREAD.into(), snapshot(State::Closed, 0, None)), []);
        assert!(state.snapshots.is_empty());
        assert!(unlink(&mut state, "b".into(), THREAD.into()).is_err());
        assert!(link(&mut state, "none".into(), THREAD.into()).is_err());
    }

    #[test]
    fn only_unfinished_works_are_looked_at() {
        let mut state = with_work("open", Status::Outbound);
        state.works.insert("done".into(), Work { status: Status::Done, ..Work::default() });
        link(&mut state, "open".into(), THREAD.into()).unwrap();
        link(&mut state, "done".into(), "https://github.com/owner/name/issues/2".into()).unwrap();
        assert_eq!(threads(&state), BTreeSet::from([Url::from(THREAD)]));

        let project = ProjectId::from("p");
        state.projects.insert(project.clone(), Project { name: "p".parse().unwrap(), url: "git@github.com:owner/name.git".into() });
        for work in state.works.values_mut() {
            work.project = Some(project.clone());
        }
        assert_eq!(branches(&state), BTreeMap::from([(WorkId::from("open"), Url::from("git@github.com:owner/name.git"))]));
    }

    #[test]
    fn a_change_reads_back_as_itself() {
        for change in [
            Change::State { from: State::Open, to: State::Closed },
            Change::Comments { added: 4 },
            Change::Checks { from: None, to: Some(Checks::Failed) },
        ] {
            assert_eq!(change.to_string().parse::<Change>().unwrap(), change);
        }
    }

    const ISSUE: &str = "https://github.com/owner/name/issues/2";

    /// An outbound Work with its pull request at `THREAD`, open, and the issue
    /// it came from, closed.
    fn outbound() -> Workit {
        let mut state = with_work("a", Status::Outbound);
        link(&mut state, "a".into(), THREAD.into()).unwrap();
        link(&mut state, "a".into(), ISSUE.into()).unwrap();
        observe(&mut state, THREAD.into(), snapshot(State::Open, 0, None));
        observe(&mut state, ISSUE.into(), snapshot(State::Closed, 0, None));
        state
    }

    fn seen(state: &mut Workit, thread: &str, now: Snapshot) -> Vec<Effect> {
        let before = state.clone();
        observe(state, thread.into(), now);
        effects(&before, state)
    }

    fn told(thread: &str, change: Change) -> Effect {
        Effect::Analyze { work: "a".into(), thread: thread.into(), change }
    }

    const MERGED: Change = Change::State { from: State::Open, to: State::Merged };

    #[test]
    fn what_asks_for_work_is_told_and_ci_only_when_it_fails() {
        let mut state = outbound();
        assert_eq!(seen(&mut state, THREAD, snapshot(State::Open, 2, Some(Checks::Pending))), [told(THREAD, Change::Comments { added: 2 })]);
        let failed = Change::Checks { from: Some(Checks::Pending), to: Some(Checks::Failed) };
        assert_eq!(seen(&mut state, THREAD, snapshot(State::Open, 2, Some(Checks::Failed))), [told(THREAD, failed)]);
        assert_eq!(seen(&mut state, THREAD, snapshot(State::Open, 2, Some(Checks::Passed))), []);
    }

    #[test]
    fn an_outbound_work_through_with_every_thread_finishes_and_waits_for_a_person() {
        let mut state = outbound();
        let finishing = Effect::Finish { work: "a".into(), updates: vec![(THREAD.into(), MERGED)] };
        assert_eq!(seen(&mut state, THREAD, snapshot(State::Merged, 0, None)), [finishing]);

        finish(&mut state, "a".into(), Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(state.works[&WorkId::from("a")].status, Status::Done);
        let waiting = &state.inbox[&WorkId::from("a")];
        assert_eq!((waiting.action, waiting.updates.clone()), (inbox::RequiredAction::Ack, vec![(THREAD.into(), MERGED)]));
        assert_eq!(seen(&mut state, THREAD, snapshot(State::Merged, 1, None)), [], "a done Work is left alone");
    }

    #[test]
    fn a_work_finishes_on_what_its_threads_are_not_only_on_what_changed() {
        let mut state = with_work("a", Status::Outbound);
        link(&mut state, "a".into(), THREAD.into()).unwrap();
        let finish = Effect::Finish { work: "a".into(), updates: Vec::new() };
        assert_eq!(seen(&mut state, THREAD, snapshot(State::Merged, 3, None)), std::slice::from_ref(&finish), "merged before the first look");

        let mut late = outbound();
        late.works.get_mut(&WorkId::from("a")).unwrap().status = Status::Queued;
        seen(&mut late, THREAD, snapshot(State::Merged, 0, None));
        late.works.get_mut(&WorkId::from("a")).unwrap().status = Status::Outbound;
        assert_eq!(seen(&mut late, THREAD, snapshot(State::Merged, 0, None)), [finish], "sent out after the merge");
    }

    #[test]
    fn a_merge_is_told_while_a_thread_is_open_or_the_work_is_not_under_way() {
        let mut state = outbound();
        let other = "https://github.com/owner/name/pull/3";
        link(&mut state, "a".into(), other.into()).unwrap();
        observe(&mut state, other.into(), snapshot(State::Open, 0, None));
        assert_eq!(seen(&mut state, THREAD, snapshot(State::Merged, 0, None)), [told(THREAD, MERGED)]);
        assert!(finish(&mut state, "a".into(), Timestamp::UNIX_EPOCH).is_err());

        let mut waiting = outbound();
        waiting.works.get_mut(&WorkId::from("a")).unwrap().status = Status::Queued;
        assert_eq!(seen(&mut waiting, THREAD, snapshot(State::Merged, 0, None)), [told(THREAD, MERGED)], "it waited for the thread");

        let mut processing = outbound();
        processing.works.get_mut(&WorkId::from("a")).unwrap().status = Status::Processing;
        let finishing = Effect::Finish { work: "a".into(), updates: vec![(THREAD.into(), MERGED)] };
        assert_eq!(seen(&mut processing, THREAD, snapshot(State::Merged, 0, None)), [finishing], "a merge ends a Work being reworked");
    }

    #[test]
    fn a_work_finishes_while_its_agent_runs() {
        let mut state = outbound();
        observe(&mut state, THREAD.into(), snapshot(State::Merged, 0, None));
        state.sessions.insert(crate::Agent::Work("a".into()), "s".into());
        state.running.insert(crate::Agent::Work("a".into()), "x".into());
        finish(&mut state, "a".into(), Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(state.works[&WorkId::from("a")].status, Status::Done);
    }

    #[test]
    fn the_agent_is_briefed_one_line_a_change_and_where_its_work_went() {
        let news = [(THREAD.into(), Change::Checks { from: None, to: Some(Checks::Failed) }), (ISSUE.into(), Change::Comments { added: 1 })];
        let sent = brief(&outbound(), &"a".into(), &news);
        assert!(sent.starts_with("# workit: forge\n"));
        assert!(sent.contains(&format!("- {THREAD}: CI failed\n- {ISSUE}: 1 new comment")));
        assert!(sent.contains("workit put your Work back in processing."));
        let queued = brief(&with_work("a", Status::Queued), &"a".into(), &news);
        assert!(!queued.contains("back in processing"), "only an outbound Work goes back");
    }
}
