//! A Work's workspace and what runs in it: a worktree of its project while
//! the Work is Active, sandboxes in it, each running a person's shell or an
//! agent's session, and the sessions the host's death interrupted.

use crate::{Refused, SandboxId, SessionId, State, WorkId, refused};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Start(SessionId),
    Resume(SessionId),
}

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

/// Opens a sandbox and starts or resumes a session in it, making the
/// workspace if needed.
pub fn launch(state: &mut State, id: WorkId, sandbox: SandboxId, launch: Launch) -> Result<(), Refused> {
    create(state, &id)?;
    if !state.is_idle(&id) {
        return Err(refused!("a session is already running in {id}"));
    }
    check_closed(state, &sandbox)?;
    let session = match launch {
        Launch::Start(session) if state.sessions.contains_key(&session) => {
            return Err(refused!("session {session} already exists"));
        }
        Launch::Start(session) => session,
        Launch::Resume(session) => {
            let owner = state.sessions.get(&session).ok_or(refused!("no session {session}"))?;
            if owner != &id {
                return Err(refused!("session {session} belongs to {owner}"));
            }
            session
        }
    };
    run(state, session, sandbox, id);
    Ok(())
}

/// The agent exits or a person stops it; its sandbox closes with it.
pub fn stop(state: &mut State, session: SessionId) -> Result<(), Refused> {
    let sandbox = state.running.get(&session).ok_or(refused!("session {session} is not running"))?.clone();
    close(state, sandbox)
}

/// The host died and the server came back: every agent that was running
/// runs again in a sandbox of its own, resuming its session, every shell is
/// gone, and what can be released now is.
pub fn restart(state: &mut State, mut new_sandbox: impl FnMut() -> SandboxId) -> Result<(), Refused> {
    state.sandboxes.clear();
    for session in std::mem::take(&mut state.running).into_keys() {
        let id = state.sessions[&session].clone();
        run(state, session, new_sandbox(), id);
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
        return Err(refused!("{id} has a sandbox open or a session waiting to resume"));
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

fn run(state: &mut State, session: SessionId, sandbox: SandboxId, id: WorkId) {
    state.sessions.insert(session.clone(), id.clone());
    state.sandboxes.insert(sandbox.clone(), id);
    state.running.insert(session, sandbox);
}

/// Closes the sandbox, ending the session running in it.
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
