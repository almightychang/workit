//! The Desk: the one agent that belongs to no Work, which a person talks to
//! to create, move and delegate Works. Its sandbox is no Work's, so its
//! requests count as from outside.

use crate::{Refused, SandboxId, SessionId, State, refused};

/// Its conversation, once started, and its sandbox while it runs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Desk {
    pub session: Option<SessionId>,
    pub sandbox: Option<SandboxId>,
}

/// Runs the Desk in a new sandbox, resuming its conversation, or starting it
/// as `fresh` the first time.
pub fn launch(state: &mut State, sandbox: SandboxId, fresh: SessionId) -> Result<(), Refused> {
    if state.desk.sandbox.is_some() {
        return Err(refused!("the Desk is already running"));
    }
    state.check_free(&sandbox)?;
    if state.desk.session.is_none() {
        state.check_unused(&fresh)?;
        state.desk.session = Some(fresh);
    }
    state.desk.sandbox = Some(sandbox);
    Ok(())
}

/// The Desk exits or a person stops it.
pub fn stop(state: &mut State) -> Result<(), Refused> {
    state.desk.sandbox.take().map(|_| ()).ok_or(refused!("the Desk is not running"))
}
