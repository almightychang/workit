//! A Work's workspace and what runs in it: a worktree of its project while
//! the Work is Active, and sandboxes in it, each running a person's shell or
//! the Work's agent.

use crate::{Refused, SandboxId, SessionId, State, WorkId, refused};

/// Opens a shell for a person, making the workspace if needed.
pub fn open(state: &mut State, sandbox: SandboxId, id: WorkId) -> Result<(), Refused> {
    check_closed(state, &sandbox)?;
    create(state, &id)?;
    state.sandboxes.insert(sandbox, id);
    Ok(())
}

pub fn close(state: &mut State, sandbox: SandboxId) -> Result<(), Refused> {
    let id = state.sandboxes.get(&sandbox).ok_or(refused!("no sandbox {sandbox}"))?.clone();
    close_in(state, &sandbox);
    settle(state, &id);
    Ok(())
}

/// Runs the Work's agent in a new sandbox, making the workspace if needed.
/// The agent resumes the Work's conversation, or starts it as `fresh` the
/// first time.
pub fn launch(state: &mut State, id: WorkId, sandbox: SandboxId, fresh: SessionId) -> Result<(), Refused> {
    create(state, &id)?;
    if !state.is_idle(&id) {
        return Err(refused!("{id}'s agent is already running"));
    }
    check_closed(state, &sandbox)?;
    if !state.sessions.contains_key(&id) {
        if state.sessions.values().any(|session| session == &fresh) {
            return Err(refused!("session {fresh} belongs to another Work"));
        }
        state.sessions.insert(id.clone(), fresh);
    }
    run(state, sandbox, id);
    Ok(())
}

/// The agent exits or a person stops it; its sandbox closes with it.
pub fn stop(state: &mut State, id: WorkId) -> Result<(), Refused> {
    let sandbox = state.running.get(&id).ok_or(refused!("{id}'s agent is not running"))?.clone();
    close(state, sandbox)
}

/// The host died and the server came back: every agent that was running
/// runs again in a sandbox of its own, resuming its conversation, every shell is
/// gone, and what can be released now is.
pub fn restart(state: &mut State, mut new_sandbox: impl FnMut() -> SandboxId) -> Result<(), Refused> {
    state.sandboxes.clear();
    for id in std::mem::take(&mut state.running).into_keys() {
        run(state, new_sandbox(), id);
    }
    for id in state.workspaces.clone() {
        settle(state, &id);
    }
    Ok(())
}

/// Ends the workspace of a Work that is not finished, to free its disk. The
/// branch stays, so opening the Work again resumes from it; whoever asks
/// commits first.
pub fn release(state: &mut State, id: WorkId) -> Result<(), Refused> {
    if !state.workspaces.contains(&id) {
        return Err(refused!("{id} has no workspace"));
    }
    if state.is_held(&id) {
        return Err(refused!("{id} has a sandbox open"));
    }
    state.workspaces.remove(&id);
    Ok(())
}

/// Releases a finished Work that nothing holds.
pub(crate) fn settle(state: &mut State, id: &WorkId) {
    if state.workspaces.contains(id) && state.is_finished(id) && !state.is_held(id) {
        state.workspaces.remove(id);
    }
}

fn run(state: &mut State, sandbox: SandboxId, id: WorkId) {
    state.sandboxes.insert(sandbox.clone(), id.clone());
    state.running.insert(id, sandbox);
}

/// Closes the sandbox, ending the agent running in it.
fn close_in(state: &mut State, sandbox: &SandboxId) {
    state.running.retain(|_, runs_in| runs_in != sandbox);
    state.sandboxes.remove(sandbox);
}

/// Makes the Work's workspace unless it has one: a finished Work, or one
/// without a project, gets none.
fn create(state: &mut State, id: &WorkId) -> Result<(), Refused> {
    if state.workspaces.contains(id) {
        return Ok(());
    }
    state.project_of(id)?;
    if state.is_finished(id) {
        return Err(refused!("{id} is finished; reopen it first"));
    }
    state.workspaces.insert(id.clone());
    Ok(())
}

fn check_closed(state: &State, sandbox: &SandboxId) -> Result<(), Refused> {
    if state.sandboxes.contains_key(sandbox) { Err(refused!("sandbox {sandbox} is already open")) } else { Ok(()) }
}
