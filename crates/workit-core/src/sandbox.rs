//! Sandboxes in a workspace: a person's shell, or an agent on a session.

use crate::{Refused, SandboxId, State, WorkId, refused, workspace};

/// Opens a shell for a person.
pub fn open(state: &mut State, sandbox: SandboxId, id: WorkId) -> Result<(), Refused> {
    check_closed(state, &sandbox)?;
    workspace::check_active(state, id)?;
    state.sandboxes.insert(sandbox, id);
    Ok(())
}

pub fn close(state: &mut State, sandbox: &SandboxId) -> Result<(), Refused> {
    let id = *state.sandboxes.get(sandbox).ok_or(refused!("no sandbox {sandbox}"))?;
    close_in(state, sandbox);
    workspace::settle(state, id);
    Ok(())
}

/// Closes the sandbox, ending the session running in it.
pub(crate) fn close_in(state: &mut State, sandbox: &SandboxId) {
    state.running.retain(|_, runs_in| runs_in != sandbox);
    state.sandboxes.remove(sandbox);
}

pub(crate) fn check_closed(state: &State, sandbox: &SandboxId) -> Result<(), Refused> {
    if state.sandboxes.contains_key(sandbox) { Err(refused!("sandbox {sandbox} is already open")) } else { Ok(()) }
}
