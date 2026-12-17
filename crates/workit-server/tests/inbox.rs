//! A Work waits for a person once its agent stops working, until a person
//! has seen it and its agent works again. The server
//! keeps all of it, so a restart finds the inbox as it was.

#[allow(dead_code)]
mod fixture;

use fixture::{active_work, start};
use workit_core::Agent;
use workit_protocol::ProgramStatus;

#[test]
fn a_restarted_server_finds_the_inbox_as_it_was() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (mut workit, id) = active_work(&dir);
    let sandbox = workit.launch(Agent::Work(id.clone())).unwrap();
    workit.reported(sandbox.clone(), ProgramStatus::Done).unwrap();
    let came = workit.load().unwrap().inbox[&id].clone();
    assert!(!came.seen);
    workit.screen(&sandbox, 80, 24, None).unwrap();
    drop(workit);

    let mut workit = start(&dir);
    let state = workit.load().unwrap();
    let waiting = &state.inbox[&id];
    assert!(waiting.seen && waiting.since == came.since, "{waiting:?}");
    let resumed = state.running[&Agent::Work(id.clone())].clone();
    workit.reported(resumed.clone(), ProgramStatus::Idle).unwrap();
    assert!(workit.load().unwrap().inbox[&id].seen, "the resumed agent waits as before");

    workit.reported(resumed.clone(), ProgramStatus::Working).unwrap();
    assert!(workit.load().unwrap().inbox.is_empty());
    workit.reported(resumed, ProgramStatus::Blocked).unwrap();
    workit.stop(Agent::Work(id.clone())).unwrap();
    assert!(workit.load().unwrap().inbox.is_empty(), "a stopped agent asks nothing");
}
