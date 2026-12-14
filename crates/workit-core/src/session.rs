//! Agent sessions: launching one in a new sandbox, stopping it, and
//! resuming the ones the host's death interrupted.

use crate::{Refused, SandboxId, Session, SessionId, State, WorkId, refused, sandbox, workspace};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Start(SessionId),
    Resume(SessionId),
}

/// Creates the workspace if needed, opens a sandbox and starts or resumes
/// a session in it.
pub fn launch(state: &mut State, id: WorkId, sandbox: SandboxId, launch: Launch) -> Result<(), Refused> {
    let exists = state.workspaces.contains(&id);
    if !exists {
        workspace::check_creatable(state, id)?;
    }
    if !state.is_idle(id) {
        return Err(refused!("a session is already running in {id}"));
    }
    sandbox::check_closed(state, &sandbox)?;
    let session = match launch {
        Launch::Start(session) if state.sessions.contains_key(&session) => {
            return Err(refused!("session {session} already exists"));
        }
        Launch::Start(session) => session,
        Launch::Resume(session) => {
            let owner = state.sessions.get(&session).ok_or(refused!("no session {session}"))?.work;
            if owner != id {
                return Err(refused!("session {session} belongs to {owner}"));
            }
            session
        }
    };
    state.workspaces.insert(id);
    run(state, session, sandbox, id);
    Ok(())
}

/// The agent exits or a person stops it; its sandbox closes with it.
pub fn stop(state: &mut State, session: &SessionId) -> Result<(), Refused> {
    let sandbox = state.running.get(session).ok_or(refused!("session {session} is not running"))?.clone();
    sandbox::close(state, &sandbox)
}

/// Resumes a session that was running when the host died. A session whose
/// Work has no workspace, or is busy, stops waiting and is left for a person
/// to launch again.
pub fn restore(state: &mut State, session: &SessionId, sandbox: SandboxId) -> Result<(), Refused> {
    let waiting = state.sessions.get(session).filter(|waiting| waiting.awaiting_restore);
    let id = waiting.ok_or(refused!("session {session} is not waiting to be restored"))?.work;
    sandbox::check_closed(state, &sandbox)?;
    if state.workspaces.contains(&id) && state.is_idle(id) {
        run(state, session.clone(), sandbox, id);
    } else {
        state.sessions.insert(session.clone(), Session { work: id, awaiting_restore: false });
        workspace::settle(state, id);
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
    let active: Vec<WorkId> = state.workspaces.iter().copied().collect();
    for id in active {
        workspace::settle(state, id);
    }
    Ok(())
}

fn run(state: &mut State, session: SessionId, sandbox: SandboxId, id: WorkId) {
    state.sessions.insert(session.clone(), Session { work: id, awaiting_restore: false });
    state.sandboxes.insert(sandbox.clone(), id);
    state.running.insert(session, sandbox);
}
