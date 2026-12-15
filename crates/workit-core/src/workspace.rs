//! A Work's workspace and what runs in sandboxes: a worktree of its project
//! while the Work is Active, the agents, a Work's and the Desk, and a
//! person's shell, one per Work.

use crate::{Agent, Program, Refused, SandboxId, SessionId, State, WorkId, refused};

/// Opens a person's shell in the Work's workspace, making the workspace if
/// needed.
pub fn open(state: &mut State, sandbox: SandboxId, id: WorkId) -> Result<(), Refused> {
    if state.shells.contains_key(&id) {
        return Err(refused!("{id} already has a shell open"));
    }
    state.check_free(&sandbox)?;
    create(state, &id)?;
    state.shells.insert(id, sandbox);
    Ok(())
}

/// The sandbox's program ended, or a person ended it.
pub fn close(state: &mut State, sandbox: SandboxId) -> Result<(), Refused> {
    let program = state.program_in(&sandbox).ok_or(refused!("no sandbox {sandbox}"))?;
    match &program {
        Program::Agent(agent) => state.running.remove(agent),
        Program::Shell(id) => state.shells.remove(id),
    };
    if let Some(id) = program.work() {
        settle(state, id);
    }
    Ok(())
}

/// Runs the agent in a new sandbox, a Work's in its workspace, made if
/// needed. It resumes its conversation, or starts it as `fresh` the first
/// time.
pub fn launch(state: &mut State, agent: Agent, sandbox: SandboxId, fresh: SessionId) -> Result<(), Refused> {
    if let Agent::Work(id) = &agent {
        create(state, id)?;
    }
    if !state.is_idle(&agent) {
        return Err(refused!("{agent}'s agent is already running"));
    }
    state.check_free(&sandbox)?;
    if !state.sessions.contains_key(&agent) {
        state.check_unused(&fresh)?;
        state.sessions.insert(agent.clone(), fresh);
    }
    state.running.insert(agent, sandbox);
    Ok(())
}

/// A person stops the agent; its sandbox closes with it.
pub fn stop(state: &mut State, agent: Agent) -> Result<(), Refused> {
    let sandbox = state.running.get(&agent).ok_or(refused!("{agent}'s agent is not running"))?.clone();
    close(state, sandbox)
}

/// The host died and the server came back: every agent that was running
/// runs again in a sandbox of its own, resuming its conversation, every
/// shell is gone, and what can be released now is.
pub fn restart(state: &mut State, mut new_sandbox: impl FnMut() -> SandboxId) -> Result<(), Refused> {
    state.shells.clear();
    state.running.values_mut().for_each(|sandbox| *sandbox = new_sandbox());
    for id in state.workspaces.clone() {
        settle(state, &id);
    }
    Ok(())
}

/// Ends the workspace of a Work that is not finished, to free its disk,
/// closing its shell. The branch stays, so opening the Work again resumes
/// from it; whoever asks commits first.
pub fn release(state: &mut State, id: WorkId) -> Result<(), Refused> {
    if !state.workspaces.contains(&id) {
        return Err(refused!("{id} has no workspace"));
    }
    if !state.is_idle(&Agent::Work(id.clone())) {
        return Err(refused!("{id}'s agent is running; stop it first"));
    }
    state.shells.remove(&id);
    state.workspaces.remove(&id);
    Ok(())
}

/// Releases a finished Work that nothing holds.
pub(crate) fn settle(state: &mut State, id: &WorkId) {
    if state.workspaces.contains(id) && state.is_finished(id) && !state.is_held(id) {
        state.workspaces.remove(id);
    }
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
