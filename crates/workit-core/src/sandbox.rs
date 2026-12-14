//! Sandboxes in a workspace: a person's shell, or an agent on a session.

use crate::{Decision, Draft, Effect, Program, Refused, SandboxId, State, WorkId, Write, refused, workspace};

/// Opens a shell for a person.
pub fn open(state: &State, sandbox: SandboxId, id: WorkId) -> Result<Decision, Refused> {
    check_closed(state, &sandbox)?;
    workspace::check_active(state, id)?;
    let project = state.project_of(id)?;
    Ok(Decision {
        writes: vec![Write::PutSandbox(sandbox.clone(), id)],
        effects: vec![Effect::Open { sandbox, work: id, project, program: Program::Shell }],
    })
}

pub fn close(state: &State, sandbox: &SandboxId) -> Result<Decision, Refused> {
    let id = *state.sandboxes.get(sandbox).ok_or(refused!("no sandbox {sandbox}"))?;
    let mut draft = Draft::new(state);
    close_in(&mut draft, sandbox.clone());
    workspace::settle(&mut draft, id);
    Ok(draft.decision())
}

/// Closes the sandbox, ending the session running in it.
pub(crate) fn close_in(draft: &mut Draft, sandbox: SandboxId) {
    let session = draft.state.running.iter().find(|(_, runs_in)| **runs_in == sandbox).map(|(session, _)| session);
    if let Some(session) = session.cloned() {
        draft.write(Write::DeleteRunning(session));
    }
    draft.write(Write::DeleteSandbox(sandbox.clone()));
    draft.effect(Effect::Close(sandbox));
}

pub(crate) fn check_closed(state: &State, sandbox: &SandboxId) -> Result<(), Refused> {
    if state.sandboxes.contains_key(sandbox) { Err(refused!("sandbox {sandbox} is already open")) } else { Ok(()) }
}
