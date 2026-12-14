//! Agent sessions: launching one in a new sandbox, stopping it, and
//! resuming the ones the host's death interrupted.

use crate::{
    Decision, Draft, Effect, Program, Refused, SandboxId, Session, SessionId, State, WorkId, Write, refused, sandbox,
    workspace,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Start(SessionId),
    Resume(SessionId),
}

impl Launch {
    pub fn session(&self) -> &SessionId {
        match self {
            Launch::Start(session) | Launch::Resume(session) => session,
        }
    }
}

/// Creates the workspace if needed, opens a sandbox and starts or resumes
/// a session in it.
pub fn launch(state: &State, id: WorkId, sandbox: SandboxId, launch: Launch) -> Result<Decision, Refused> {
    let exists = state.workspaces.contains(&id);
    let new_workspace = if exists { None } else { Some(workspace::check_creatable(state, id)?) };
    if !state.is_idle(id) {
        return Err(refused!("a session is already running in {id}"));
    }
    sandbox::check_closed(state, &sandbox)?;
    match &launch {
        Launch::Start(session) if state.sessions.contains_key(session) => {
            return Err(refused!("session {session} already exists"));
        }
        Launch::Start(_) => {}
        Launch::Resume(session) => {
            let owner = state.sessions.get(session).ok_or(refused!("no session {session}"))?.work;
            if owner != id {
                return Err(refused!("session {session} belongs to {owner}"));
            }
        }
    }
    let mut draft = Draft::new(state);
    if let Some(project) = new_workspace {
        draft.write(Write::PutWorkspace(id));
        draft.effect(Effect::AddWorktree { project, work: id });
    }
    run(&mut draft, launch, sandbox, id)?;
    Ok(draft.decision())
}

/// The agent exits or a person stops it; its sandbox closes with it.
pub fn stop(state: &State, session: &SessionId) -> Result<Decision, Refused> {
    let sandbox = state.running.get(session).ok_or(refused!("session {session} is not running"))?;
    sandbox::close(state, sandbox)
}

/// Resumes a session that was running when the host died. A session whose
/// Work has no workspace, or is busy, stops waiting and is left for a person
/// to launch again.
pub fn restore(state: &State, session: &SessionId, sandbox: SandboxId) -> Result<Decision, Refused> {
    let waiting = state.sessions.get(session).filter(|waiting| waiting.awaiting_restore);
    let id = waiting.ok_or(refused!("session {session} is not waiting to be restored"))?.work;
    sandbox::check_closed(state, &sandbox)?;
    let mut draft = Draft::new(state);
    if state.workspaces.contains(&id) && state.is_idle(id) {
        run(&mut draft, Launch::Resume(session.clone()), sandbox, id)?;
    } else {
        draft.write(Write::PutSession(session.clone(), Session { work: id, awaiting_restore: false }));
        workspace::settle(&mut draft, id);
    }
    Ok(draft.decision())
}

/// The host died and the server came back: every sandbox is gone, the
/// sessions that were running wait to be restored, and what can be released
/// now is.
pub fn host_dies(state: &State) -> Decision {
    let mut draft = Draft::new(state);
    for session in state.running.keys() {
        let work = state.sessions[session].work;
        draft.write(Write::PutSession(session.clone(), Session { work, awaiting_restore: true }));
    }
    for sandbox in state.sandboxes.keys() {
        sandbox::close_in(&mut draft, sandbox.clone());
    }
    for &id in &state.workspaces {
        workspace::settle(&mut draft, id);
    }
    draft.decision()
}

fn run(draft: &mut Draft, launch: Launch, sandbox: SandboxId, id: WorkId) -> Result<(), Refused> {
    let (session, project) = (launch.session().clone(), draft.state.project_of(id)?);
    draft.write(Write::PutSession(session.clone(), Session { work: id, awaiting_restore: false }));
    draft.write(Write::PutSandbox(sandbox.clone(), id));
    draft.write(Write::PutRunning(session, sandbox.clone()));
    draft.effect(Effect::Open { sandbox, work: id, project, program: Program::Agent(launch) });
    Ok(())
}
