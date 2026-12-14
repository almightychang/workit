//! A Work's ticket: creating it and replacing it whole.

use crate::{Refused, SandboxId, State, Ticket, WorkId, project, refused, workspace};

/// Where a request comes from, as the request itself says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Outside,
    Inside(SandboxId),
}

pub fn create(state: &mut State, id: WorkId, ticket: Ticket) -> Result<(), Refused> {
    project::check_known(state, ticket.project)?;
    state.works.create(id, ticket)
}

/// While a session runs, only the Work's own sandboxes may change its
/// ticket, and while it has a workspace it stays in its project.
/// Finishing it releases the Work if nothing holds it.
pub fn apply(state: &mut State, actor: &Actor, id: WorkId, ticket: Ticket) -> Result<(), Refused> {
    let moves = state.works.ticket(id)?.project != ticket.project;
    if !state.is_idle(id) && !is_inside(state, actor, id) {
        return Err(refused!("a session is running in {id}; change it from one of its sandboxes"));
    }
    project::check_known(state, ticket.project)?;
    if moves && state.workspaces.contains(&id) {
        return Err(refused!("{id} has a workspace; it stays in its project until released"));
    }
    state.works.apply(id, ticket)?;
    workspace::settle(state, id);
    Ok(())
}

fn is_inside(state: &State, actor: &Actor, id: WorkId) -> bool {
    matches!(actor, Actor::Inside(sandbox) if state.sandboxes.get(sandbox) == Some(&id))
}
