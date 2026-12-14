//! A Work's workspace: a worktree of its project, there while the Work is
//! Active.

use crate::{Decision, Draft, Effect, ProjectId, Refused, State, WorkId, Write, refused, sandbox};

pub fn create(state: &State, id: WorkId) -> Result<Decision, Refused> {
    let project = check_creatable(state, id)?;
    Ok(Decision {
        writes: vec![Write::PutWorkspace(id)],
        effects: vec![Effect::AddWorktree { project, work: id }],
    })
}

/// Closes the Work's sandboxes, ending their sessions, and ends its
/// workspace.
pub fn delete(state: &State, id: WorkId) -> Result<Decision, Refused> {
    check_active(state, id)?;
    let mut draft = Draft::new(state);
    release(&mut draft, id);
    Ok(draft.decision())
}

/// The project the new workspace is cut from.
pub(crate) fn check_creatable(state: &State, id: WorkId) -> Result<ProjectId, Refused> {
    let project = state.project_of(id)?;
    if state.works.is_finished(id) {
        return Err(refused!("{id} is finished; reopen it first"));
    }
    if state.workspaces.contains(&id) {
        return Err(refused!("{id} already has a workspace"));
    }
    if state.workspaces.len() >= state.limit {
        return Err(refused!("{} Works are already active", state.limit));
    }
    Ok(project)
}

pub(crate) fn check_active(state: &State, id: WorkId) -> Result<(), Refused> {
    if state.workspaces.contains(&id) { Ok(()) } else { Err(refused!("{id} has no workspace")) }
}

/// Releases a finished Work that nothing holds.
pub(crate) fn settle(draft: &mut Draft, id: WorkId) {
    let state = &draft.state;
    if state.workspaces.contains(&id) && state.works.is_finished(id) && !state.is_held(id) {
        release(draft, id);
    }
}

fn release(draft: &mut Draft, id: WorkId) {
    let inside: Vec<_> = draft.state.sandboxes_of(id).cloned().collect();
    for sandbox in inside {
        sandbox::close_in(draft, sandbox);
    }
    draft.write(Write::DeleteWorkspace(id));
}
