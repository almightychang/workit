//! How a Work's workspace opens and closes with what runs in it: a shell or
//! a launch opens it, and it closes once the Work is finished and nothing
//! runs there, or when it is released.

use std::collections::BTreeSet;

use crate::sandbox::{self, Fresh};
use crate::work::{self, Status};
use crate::{AccountName, Program, Refused, SandboxId, State, WorkId, Workspace, desk, refused};

/// Opens a person's shell in the Work's workspace.
pub fn open_shell(state: &mut State, sandbox: SandboxId, id: &WorkId) -> Result<(), Refused> {
    let workspace = open(state, id)?;
    sandbox::open_shell(&mut state.sandboxes, sandbox, workspace)
}

/// Runs the Work's agent, begun as `fresh` if it has none. A Work not yet
/// under way is from then on.
pub fn launch(state: &mut State, id: &WorkId, account: Option<AccountName>, fresh: Fresh) -> Result<(), Refused> {
    let workspace = open(state, id)?;
    sandbox::launch(&mut state.sandboxes, workspace, account, fresh).map_err(|Refused(why)| refused!("{id}: {why}"))?;
    work::move_on(state, id, &[Status::Inbound, Status::Queued], Status::Processing)
}

/// Runs the Desk's agent, begun as `fresh` if it has none.
pub fn launch_desk(state: &mut State, fresh: Fresh) -> Result<(), Refused> {
    sandbox::launch(&mut state.sandboxes, desk::workspace(), None, fresh)
}

/// The sandbox's program ended.
pub fn exited(state: &mut State, sandbox: &SandboxId) -> Result<(), Refused> {
    let workspace = sandbox::end(&mut state.sandboxes, sandbox)?;
    if let Some(id) = state.work_in(&workspace).cloned() {
        settle(state, &id);
    }
    Ok(())
}

/// A person stops the Work's agent, and whatever else runs in its workspace.
pub fn stop(state: &mut State, id: &WorkId) -> Result<(), Refused> {
    if !state.is_running(id) {
        return Err(refused!("{id}'s agent is not running"));
    }
    sandbox::end_all_in(&mut state.sandboxes, &id.workspace());
    settle(state, id);
    Ok(())
}

/// The host died and the server came back: every agent that was running
/// runs again but the `lost` ones, every shell is gone, and what can close
/// now does.
pub fn restart(state: &mut State, lost: &BTreeSet<SandboxId>) {
    state.sandboxes.retain(|id, sandbox| match &mut sandbox.program {
        Program::Agent(agent) => {
            agent.is_running &= !lost.contains(id);
            true
        }
        Program::Shell => false,
    });
    for id in state.works.keys().cloned().collect::<Vec<_>>() {
        settle(state, &id);
    }
}

/// Closes the workspace of a Work that is not finished, to free its disk,
/// ending its shells. The branch stays, so opening the Work again resumes
/// from it; whoever asks commits first.
pub fn release(state: &mut State, id: &WorkId) -> Result<(), Refused> {
    let workspace = id.workspace();
    if !state.open.contains(&workspace) {
        return Err(refused!("{id} has no workspace"));
    }
    if state.is_running(id) {
        return Err(refused!("{id}'s agent is running; stop it first"));
    }
    sandbox::end_all_in(&mut state.sandboxes, &workspace);
    state.open.remove(&workspace);
    Ok(())
}

/// Closes the workspace of a finished Work once nothing runs in it.
pub(crate) fn settle(state: &mut State, id: &WorkId) {
    let workspace = id.workspace();
    if state.is_finished(id) && state.running_in(&workspace).next().is_none() {
        state.open.remove(&workspace);
    }
}

/// The Work's workspace, opened unless it is: a finished Work's stays
/// closed.
fn open(state: &mut State, id: &WorkId) -> Result<Workspace, Refused> {
    state.work(id)?;
    let workspace = id.workspace();
    if !state.open.contains(&workspace) {
        if state.is_finished(id) {
            return Err(refused!("{id} is finished; reopen it first"));
        }
        state.open.insert(workspace.clone());
    }
    Ok(workspace)
}
