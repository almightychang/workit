//! A Work's ticket: creating it and replacing it whole.

use crate::{Decision, Draft, Refused, SandboxId, State, Ticket, WorkId, Write, project, refused, workspace};

/// Where a request comes from, as the request itself says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Outside,
    Inside(SandboxId),
}

pub fn create(state: &State, id: WorkId, ticket: Ticket) -> Result<Decision, Refused> {
    project::check_known(state, ticket.project)?;
    state.works.accepts_new(id, &ticket)?;
    Ok(Decision { writes: vec![Write::PutWork(id, ticket)], effects: vec![] })
}

/// While a session runs, only the Work's own sandboxes may change its
/// ticket, and while it has a workspace it stays in its project.
/// Finishing it releases the Work if nothing holds it.
pub fn apply(state: &State, actor: &Actor, id: WorkId, ticket: Ticket) -> Result<Decision, Refused> {
    let moves = state.works.ticket(id)?.project != ticket.project;
    if !state.is_idle(id) && !is_inside(state, actor, id) {
        return Err(refused!("a session is running in {id}; change it from one of its sandboxes"));
    }
    project::check_known(state, ticket.project)?;
    if moves && state.workspaces.contains(&id) {
        return Err(refused!("{id} has a workspace; it stays in its project until released"));
    }
    state.works.accepts(id, &ticket)?;
    let mut draft = Draft::new(state);
    draft.write(Write::PutWork(id, ticket));
    workspace::settle(&mut draft, id);
    Ok(draft.decision())
}

fn is_inside(state: &State, actor: &Actor, id: WorkId) -> bool {
    matches!(actor, Actor::Inside(sandbox) if state.sandboxes.get(sandbox) == Some(&id))
}
