//! A Work's workspace and what runs in it: a worktree of its project while
//! the Work is Active, sandboxes in it, each running a person's shell or an
//! agent's session, and the sessions the host's death interrupted.

use crate::{Refused, SandboxId, Session, SessionId, State, WorkId, refused};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Start(SessionId),
    Resume(SessionId),
}

pub fn create(state: &mut State, id: WorkId) -> Result<(), Refused> {
    check_creatable(state, &id)?;
    state.workspaces.insert(id);
    Ok(())
}

/// Closes the Work's sandboxes, ending their sessions, and ends its
/// workspace.
pub fn delete(state: &mut State, id: WorkId) -> Result<(), Refused> {
    check_active(state, &id)?;
    release(state, &id);
    Ok(())
}

/// Opens a shell for a person.
pub fn open(state: &mut State, sandbox: SandboxId, id: WorkId) -> Result<(), Refused> {
    check_closed(state, &sandbox)?;
    check_active(state, &id)?;
    state.sandboxes.insert(sandbox, id);
    Ok(())
}

pub fn close(state: &mut State, sandbox: SandboxId) -> Result<(), Refused> {
    let id = state.sandboxes.get(&sandbox).ok_or(refused!("no sandbox {sandbox}"))?.clone();
    close_in(state, &sandbox);
    settle(state, &id);
    Ok(())
}

/// Creates the workspace if needed, opens a sandbox and starts or resumes
/// a session in it.
pub fn launch(state: &mut State, id: WorkId, sandbox: SandboxId, launch: Launch) -> Result<(), Refused> {
    if !state.workspaces.contains(&id) {
        check_creatable(state, &id)?;
    }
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
            let owner = &state.sessions.get(&session).ok_or(refused!("no session {session}"))?.work;
            if owner != &id {
                return Err(refused!("session {session} belongs to {owner}"));
            }
            session
        }
    };
    state.workspaces.insert(id.clone());
    run(state, session, sandbox, id);
    Ok(())
}

/// The agent exits or a person stops it; its sandbox closes with it.
pub fn stop(state: &mut State, session: SessionId) -> Result<(), Refused> {
    let sandbox = state.running.get(&session).ok_or(refused!("session {session} is not running"))?.clone();
    close(state, sandbox)
}

/// Resumes a session that was running when the host died. A session whose
/// Work has no workspace, or is busy, stops waiting and is left for a person
/// to launch again.
pub fn restore(state: &mut State, session: SessionId, sandbox: SandboxId) -> Result<(), Refused> {
    let waiting = state.sessions.get(&session).filter(|waiting| waiting.awaiting_restore);
    let id = waiting.ok_or(refused!("session {session} is not waiting to be restored"))?.work.clone();
    check_closed(state, &sandbox)?;
    if state.workspaces.contains(&id) && state.is_idle(&id) {
        run(state, session, sandbox, id);
    } else {
        state.sessions.insert(session, Session { work: id.clone(), awaiting_restore: false });
        settle(state, &id);
    }
    Ok(())
}

/// The host died and the server came back: every sandbox is gone, the
/// sessions that were running wait to be restored, and what can be released
/// now is.
pub fn host_dies(state: &mut State) -> Result<(), Refused> {
    for session in std::mem::take(&mut state.running).keys() {
        state.sessions.get_mut(session).expect("a running session is recorded").awaiting_restore = true;
    }
    state.sandboxes.clear();
    for id in state.workspaces.clone() {
        settle(state, &id);
    }
    Ok(())
}

/// Releases a finished Work that nothing holds.
pub(crate) fn settle(state: &mut State, id: &WorkId) {
    if state.workspaces.contains(id) && state.is_finished(id) && !state.is_held(id) {
        release(state, id);
    }
}

fn release(state: &mut State, id: &WorkId) {
    let inside: Vec<SandboxId> = state.sandboxes_of(id).cloned().collect();
    for sandbox in inside {
        close_in(state, &sandbox);
    }
    state.workspaces.remove(id);
}

fn run(state: &mut State, session: SessionId, sandbox: SandboxId, id: WorkId) {
    state.sessions.insert(session.clone(), Session { work: id.clone(), awaiting_restore: false });
    state.sandboxes.insert(sandbox.clone(), id);
    state.running.insert(session, sandbox);
}

/// Closes the sandbox, ending the session running in it.
fn close_in(state: &mut State, sandbox: &SandboxId) {
    state.running.retain(|_, runs_in| runs_in != sandbox);
    state.sandboxes.remove(sandbox);
}

fn check_creatable(state: &State, id: &WorkId) -> Result<(), Refused> {
    state.project_of(id)?;
    if state.is_finished(id) {
        return Err(refused!("{id} is finished; reopen it first"));
    }
    if state.workspaces.contains(id) {
        return Err(refused!("{id} already has a workspace"));
    }
    Ok(())
}

fn check_active(state: &State, id: &WorkId) -> Result<(), Refused> {
    if state.workspaces.contains(id) { Ok(()) } else { Err(refused!("{id} has no workspace")) }
}

fn check_closed(state: &State, sandbox: &SandboxId) -> Result<(), Refused> {
    if state.sandboxes.contains_key(sandbox) { Err(refused!("sandbox {sandbox} is already open")) } else { Ok(()) }
}
