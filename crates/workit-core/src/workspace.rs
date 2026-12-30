//! A Work's workspace and what runs in sandboxes: a worktree of its project
//! while the Work is Active, the agents, a Work's and the Desk's, and a
//! person's shells.

use std::collections::BTreeMap;

use crate::work::{self, Status};
use crate::{Account, Agent, AgentId, Refused, SandboxId, SessionId, State, WorkId, Workspace, refused};

/// Opens a person's shell in the Work's workspace, making the workspace if
/// needed.
pub fn open(state: &mut State, sandbox: SandboxId, id: WorkId) -> Result<(), Refused> {
    state.check_free(&sandbox)?;
    create(state, &id)?;
    state.shells.insert(sandbox, id);
    Ok(())
}

/// The sandbox's program ended, or a person ended it.
pub fn close(state: &mut State, sandbox: SandboxId) -> Result<(), Refused> {
    let program = state.program_in(&sandbox).ok_or(refused!("no sandbox {sandbox}"))?;
    let workspace = state.workspace_of(&program);
    state.agents.values_mut().filter(|agent| agent.sandbox.as_ref() == Some(&sandbox)).for_each(|agent| agent.sandbox = None);
    state.shells.remove(&sandbox);
    if let Some(id) = workspace.work() {
        settle(state, id);
    }
    Ok(())
}

/// The workspace's agent, once begun. It stays on the account it began on:
/// asking for another is refused.
pub fn agent_on(state: &State, workspace: &Workspace, account: Option<&Account>) -> Result<Option<AgentId>, Refused> {
    match (state.agent_in(workspace), account) {
        (Some((_, agent)), Some(account)) if agent.account != *account => {
            Err(refused!("{workspace}'s agent is on {}, where its conversation is kept", agent.account))
        }
        (agent, _) => Ok(agent.map(|(id, _)| id.clone())),
    }
}

/// Begins a conversation on the account, as `session`, in a workspace that
/// has no agent yet. The agent does not run until `run`.
pub fn begin(state: &mut State, id: AgentId, workspace: Workspace, account: Account, session: SessionId) -> Result<(), Refused> {
    if state.agent_in(&workspace).is_some() {
        return Err(refused!("{workspace} has an agent already"));
    }
    if state.agents.contains_key(&id) {
        return Err(refused!("agent {id} already exists"));
    }
    if let Some(work) = workspace.work() {
        state.work(work)?;
    }
    state.check_unused(&session)?;
    state.agents.insert(id, Agent { workspace, account, session, sandbox: None });
    Ok(())
}

/// Runs the agent in a new sandbox, a Work's in its worktree, made if
/// needed, to go on with its conversation.
pub fn run(state: &mut State, id: &AgentId, sandbox: SandboxId) -> Result<(), Refused> {
    let Agent { workspace, sandbox: running, .. } = state.agent(id)?.clone();
    if running.is_some() {
        return Err(refused!("{workspace}'s agent is already running"));
    }
    if let Some(work) = workspace.work() {
        create(state, work)?;
        work::move_on(state, work, &[Status::Inbound, Status::Queued], Status::Processing)?;
    }
    state.check_free(&sandbox)?;
    state.agents.entry(id.clone()).and_modify(|agent| agent.sandbox = Some(sandbox));
    Ok(())
}

/// A person stops the agent; its sandbox closes with it, and a Work's
/// shells too.
pub fn stop(state: &mut State, id: &AgentId) -> Result<(), Refused> {
    let Agent { workspace, sandbox, .. } = state.agent(id)?.clone();
    let sandbox = sandbox.ok_or(refused!("{workspace}'s agent is not running"))?;
    state.shells.retain(|_, work| Some(&*work) != workspace.work());
    close(state, sandbox)
}

/// The host died and the server came back: every agent that was running
/// runs again in the new sandbox given for it, resuming its conversation,
/// every shell is gone, and what can be released now is.
pub fn restart(state: &mut State, mut sandboxes: BTreeMap<AgentId, SandboxId>) -> Result<(), Refused> {
    state.shells.clear();
    for (id, agent) in &mut state.agents {
        if let Some(sandbox) = &mut agent.sandbox {
            *sandbox = sandboxes.remove(id).ok_or(refused!("no new sandbox for agent {id}"))?;
        }
    }
    for id in state.workspaces.clone() {
        settle(state, &id);
    }
    Ok(())
}

/// Ends the workspace of a Work that is not finished, to free its disk,
/// closing its shells. The branch stays, so opening the Work again resumes
/// from it; whoever asks commits first.
pub fn release(state: &mut State, id: WorkId) -> Result<(), Refused> {
    if !state.workspaces.contains(&id) {
        return Err(refused!("{id} has no workspace"));
    }
    if state.is_running(&id) {
        return Err(refused!("{id}'s agent is running; stop it first"));
    }
    state.shells.retain(|_, work| *work != id);
    state.workspaces.remove(&id);
    Ok(())
}

/// Releases a finished Work that nothing holds.
pub(crate) fn settle(state: &mut State, id: &WorkId) {
    if state.workspaces.contains(id) && state.is_finished(id) && !state.is_held(id) {
        state.workspaces.remove(id);
    }
}

/// Makes the Work's workspace unless it has one: a finished Work gets none.
fn create(state: &mut State, id: &WorkId) -> Result<(), Refused> {
    if state.workspaces.contains(id) {
        return Ok(());
    }
    state.work(id)?;
    if state.is_finished(id) {
        return Err(refused!("{id} is finished; reopen it first"));
    }
    state.workspaces.insert(id.clone());
    Ok(())
}
