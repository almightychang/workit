//! What waits for a person, and what they are to do about it: respond to a
//! Work's agent, or acknowledge that the forge finished a Work. A Work
//! comes in once and goes when a person has seen it and its agent works
//! again, or when they dismiss it; a server that restarts finds it as it
//! was.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::watch::Change;
use crate::{Agent, Program, Refused, SandboxId, State, Url, WorkId, refused};

#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub action: RequiredAction,
    pub since: Timestamp,
    /// Whether a person has seen it since it came in.
    pub seen: bool,
    /// What changed on the Work's threads while it waits.
    pub updates: Vec<(Url, Change)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequiredAction {
    /// Its agent waits for a person's word.
    Respond,
    /// The forge finished it, and a person is to know.
    Ack,
}

impl RequiredAction {
    pub const ALL: [RequiredAction; 2] = [RequiredAction::Respond, RequiredAction::Ack];
}

serde_plain::derive_display_from_serialize!(RequiredAction);
serde_plain::derive_fromstr_from_deserialize!(RequiredAction);

/// The agent in the sandbox reported it works, or waits. Waiting brings its
/// Work in; working takes it out, since what the agent said is no longer its
/// last word, unless it holds news from the forge no one has seen yet.
pub fn report(state: &mut State, sandbox: &SandboxId, works: bool, now: Timestamp) {
    let Some(work) = work_of(state, sandbox) else { return };
    match state.inbox.get(&work) {
        Some(waiting) if works && waiting.action == RequiredAction::Respond && (waiting.seen || waiting.updates.is_empty()) => {
            state.inbox.remove(&work);
        }
        None if !works => {
            state.inbox.insert(work, Waiting { action: RequiredAction::Respond, since: now, seen: false, updates: Vec::new() });
        }
        _ => {}
    }
}

/// The Work's agent is told what changed on its threads; a person is to
/// see it, and what the agent makes of it.
pub fn told(state: &mut State, work: WorkId, updates: Vec<(Url, Change)>, now: Timestamp) {
    let earlier = state.inbox.remove(&work).map(|waiting| waiting.updates).unwrap_or_default();
    state.inbox.insert(work, Waiting { action: RequiredAction::Respond, since: now, seen: false, updates: [earlier, updates].concat() });
}

/// A person sees the sandbox's agent.
pub fn see(state: &mut State, sandbox: &SandboxId) {
    let Some(work) = work_of(state, sandbox) else { return };
    if let Some(waiting) = state.inbox.get_mut(&work) {
        waiting.seen = true;
    }
}

/// A person stopped the agent: nothing waits on it any more.
pub fn stopped(state: &mut State, agent: &Agent) {
    if let Agent::Work(work) = agent
        && state.inbox.get(work).is_some_and(|waiting| waiting.action == RequiredAction::Respond)
    {
        state.inbox.remove(work);
    }
}

/// The forge finished the Work for what changed on the thread.
pub fn finished(state: &mut State, work: WorkId, updates: Vec<(Url, Change)>, now: Timestamp) {
    state.inbox.insert(work, Waiting { action: RequiredAction::Ack, since: now, seen: false, updates });
}

/// A person acknowledged that the forge finished the Work.
pub fn dismiss(state: &mut State, work: &WorkId) -> Result<(), Refused> {
    match state.inbox.get(work) {
        Some(waiting) if waiting.action == RequiredAction::Ack => {
            state.inbox.remove(work);
            Ok(())
        }
        _ => Err(refused!("{work} has nothing to dismiss")),
    }
}

fn work_of(state: &State, sandbox: &SandboxId) -> Option<WorkId> {
    match state.program_in(sandbox)? {
        Program::Agent(Agent::Work(work)) => Some(work),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Work;
    use crate::watch::{Checks, State as Thread};

    const THREAD: &str = "https://github.com/owner/name/pull/1";

    fn running() -> State {
        let mut state = State::default();
        state.works.insert("a".into(), Work::default());
        state.sessions.insert(Agent::Work("a".into()), "s".into());
        state.running.insert(Agent::Work("a".into()), "x".into());
        state
    }

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(seconds).unwrap()
    }

    fn waiting(state: &State) -> Option<Waiting> {
        state.inbox.get(&WorkId::from("a")).cloned()
    }

    fn failed() -> (Url, Change) {
        (THREAD.into(), Change::Checks { from: Some(Checks::Pending), to: Some(Checks::Failed) })
    }

    #[test]
    fn a_work_comes_in_when_its_agent_waits_and_goes_while_it_works() {
        let mut state = running();
        report(&mut state, &"x".into(), false, at(1));
        report(&mut state, &"x".into(), true, at(2));
        assert_eq!(waiting(&state), None, "what the agent said before it went on is no longer its last word");
        report(&mut state, &"x".into(), false, at(3));
        assert_eq!(waiting(&state).map(|waiting| (waiting.since, waiting.seen)), Some((at(3), false)));

        see(&mut state, &"x".into());
        report(&mut state, &"x".into(), false, at(4));
        assert_eq!(waiting(&state).map(|waiting| (waiting.since, waiting.seen)), Some((at(3), true)), "a restarted agent waits as before");
        report(&mut state, &"x".into(), true, at(5));
        assert_eq!(waiting(&state), None);
    }

    #[test]
    fn updates_told_to_the_agent_waits_through_its_work_for_a_person() {
        let mut state = running();
        report(&mut state, &"x".into(), false, at(1));
        see(&mut state, &"x".into());
        told(&mut state, "a".into(), vec![failed()], at(2));
        report(&mut state, &"x".into(), true, at(3));
        report(&mut state, &"x".into(), false, at(4));
        assert_eq!(waiting(&state), Some(Waiting { action: RequiredAction::Respond, since: at(2), seen: false, updates: vec![failed()] }));
    }

    #[test]
    fn a_stop_takes_a_response_away_and_only_a_finish_is_dismissed() {
        let mut state = running();
        report(&mut state, &"x".into(), false, at(1));
        assert!(dismiss(&mut state, &"a".into()).is_err());
        stopped(&mut state, &Agent::Work("a".into()));
        assert_eq!(waiting(&state), None);

        let merged = (Url::from(THREAD), Change::State { from: Thread::Open, to: Thread::Merged });
        finished(&mut state, "a".into(), vec![merged], at(2));
        see(&mut state, &"x".into());
        report(&mut state, &"x".into(), true, at(3));
        assert_eq!(waiting(&state).map(|waiting| waiting.action), Some(RequiredAction::Ack), "a finish waits for a person, whatever the agent does");
        stopped(&mut state, &Agent::Work("a".into()));
        assert!(dismiss(&mut state, &"a".into()).is_ok());
        assert!(dismiss(&mut state, &"a".into()).is_err());
    }

    #[test]
    fn the_desk_and_closed_sandboxes_bring_nothing_in() {
        let mut state = running();
        report(&mut state, &"gone".into(), false, at(1));
        assert!(state.inbox.is_empty());
    }
}
