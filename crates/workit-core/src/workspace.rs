//! A Work's workspace: a worktree of its project, there while the Work is
//! Active.

use crate::{Refused, State, WorkId, refused, sandbox};

pub fn create(state: &mut State, id: WorkId) -> Result<(), Refused> {
    check_creatable(state, id)?;
    state.workspaces.insert(id);
    Ok(())
}

/// Closes the Work's sandboxes, ending their sessions, and ends its
/// workspace.
pub fn delete(state: &mut State, id: WorkId) -> Result<(), Refused> {
    check_active(state, id)?;
    release(state, id);
    Ok(())
}

pub(crate) fn check_creatable(state: &State, id: WorkId) -> Result<(), Refused> {
    state.project_of(id)?;
    if state.works.is_finished(id) {
        return Err(refused!("{id} is finished; reopen it first"));
    }
    if state.workspaces.contains(&id) {
        return Err(refused!("{id} already has a workspace"));
    }
    if state.workspaces.len() >= state.limit {
        return Err(refused!("{} Works are already active", state.limit));
    }
    Ok(())
}

pub(crate) fn check_active(state: &State, id: WorkId) -> Result<(), Refused> {
    if state.workspaces.contains(&id) { Ok(()) } else { Err(refused!("{id} has no workspace")) }
}

/// Releases a finished Work that nothing holds.
pub(crate) fn settle(state: &mut State, id: WorkId) {
    if state.workspaces.contains(&id) && state.works.is_finished(id) && !state.is_held(id) {
        release(state, id);
    }
}

fn release(state: &mut State, id: WorkId) {
    let inside: Vec<_> = state.sandboxes_of(id).cloned().collect();
    for sandbox in inside {
        sandbox::close_in(state, &sandbox);
    }
    state.workspaces.remove(&id);
}
