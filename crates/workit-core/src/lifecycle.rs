use std::collections::BTreeSet;

use crate::sandbox::{self, Fresh};
use crate::work::{self, Status};
use crate::{AccountName, Program, Refused, SandboxId, State, WorkId, Workspace, desk, refused};

pub fn open_shell(state: &mut State, sandbox: SandboxId, id: &WorkId) -> Result<(), Refused> {
    let workspace = open(state, id)?;
    sandbox::open_shell(&mut state.sandboxes, sandbox, workspace)
}

pub fn launch(state: &mut State, id: &WorkId, account: Option<AccountName>, fresh: Fresh) -> Result<(), Refused> {
    let workspace = open(state, id)?;
    sandbox::launch(&mut state.sandboxes, workspace, account, fresh).map_err(|Refused(why)| refused!("{id}: {why}"))?;
    work::move_on(state, id, &[Status::Inbound, Status::Queued], Status::Processing)
}

pub fn launch_desk(state: &mut State, fresh: Fresh) -> Result<(), Refused> {
    sandbox::launch(&mut state.sandboxes, desk::workspace(), None, fresh)
}

pub fn exited(state: &mut State, sandbox: &SandboxId) -> Result<(), Refused> {
    let workspace = sandbox::end(&mut state.sandboxes, sandbox)?;
    if let Some(id) = state.work_in(&workspace).cloned() {
        settle(state, &id);
    }
    Ok(())
}

pub fn stop(state: &mut State, id: &WorkId) -> Result<(), Refused> {
    if !state.is_running(id) {
        return Err(refused!("{id}'s agent is not running"));
    }
    sandbox::end_all_in(&mut state.sandboxes, &id.workspace());
    settle(state, id);
    Ok(())
}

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

pub(crate) fn settle(state: &mut State, id: &WorkId) {
    let workspace = id.workspace();
    if state.is_finished(id) && state.running_in(&workspace).next().is_none() {
        state.open.remove(&workspace);
    }
}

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
