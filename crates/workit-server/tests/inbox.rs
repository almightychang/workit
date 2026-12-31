//! A Work's news waits for a person: its agent ends a turn, and the Work is
//! in the Inbox until a person sees its agent, stops it or dismisses it.
//! The server keeps the Inbox, so a restart finds it as it was, and an agent
//! that starts again has said nothing new.

#[allow(dead_code)]
mod fixture;

use std::time::{Duration, Instant};

use fixture::{active_work, start};
use workit_core::SandboxId;
use workit_server::{Ended, Event, Workit};

#[test]
fn a_work_comes_in_when_its_agent_ends_a_turn_and_goes_once_a_person_sees_it() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (mut workit, id) = active_work(&dir);
    let sandbox = workit.launch(id.clone(), None).unwrap();
    workit.input(&sandbox, b"printf '\\033]7501;state=working\\007\\033]7501;state=done\\007'\r".to_vec()).unwrap();
    assert_eq!(turn_ended(&mut workit), Some(sandbox.clone()), "the terminal hears the turn end");
    workit.turn_ended(sandbox.clone()).unwrap();
    assert!(workit.load().unwrap().inbox.contains_key(&id));
    drop(workit);

    let mut workit = start(&dir);
    assert!(workit.load().unwrap().inbox.contains_key(&id), "a restart keeps it");
    workit.screen(&sandbox, 80, 24, None).unwrap();
    assert!(workit.load().unwrap().inbox.is_empty(), "seeing the agent checks it");

    workit.turn_ended(sandbox.clone()).unwrap();
    workit.stop(id.clone()).unwrap();
    assert!(workit.load().unwrap().inbox.is_empty(), "stopping the agent checks it");
    workit.turn_ended(sandbox).unwrap();
    assert!(workit.load().unwrap().inbox.is_empty(), "a turn heard of once the agent stopped is no news");
}

#[test]
fn a_dismissed_work_stays_out_of_the_inbox_through_a_restart() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (mut workit, id) = active_work(&dir);
    let sandbox = workit.launch(id.clone(), None).unwrap();
    workit.turn_ended(sandbox).unwrap();
    workit.dismiss(id.clone()).unwrap();
    assert!(workit.dismiss(id.clone()).is_err(), "nothing is left to dismiss");
    drop(workit);

    let workit = start(&dir);
    assert!(workit.load().unwrap().inbox.is_empty());
}

/// The sandbox whose program ended a turn, among the events of a while.
fn turn_ended(workit: &mut Workit) -> Option<SandboxId> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Some(event) = workit.next(Some(deadline.saturating_duration_since(Instant::now()))) {
        if let Event::Ended(Ended::Turn(run)) = event {
            return Some(run.sandbox);
        }
    }
    None
}
