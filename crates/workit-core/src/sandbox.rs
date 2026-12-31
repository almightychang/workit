//! A sandbox: one program, confined to the workspace it works in. An agent
//! keeps its sandbox while it does not run, so the sandbox's id is how to
//! reach that agent for good; a shell's goes when the shell ends.

use std::collections::BTreeMap;

use crate::{AccountName, Agent, Refused, SandboxId, SessionId, Workspace, refused};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sandbox {
    pub workspace: Workspace,
    pub program: Program,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Program {
    Agent(Agent),
    /// A person's shell, which runs as long as it is there.
    Shell,
}

/// Every sandbox there is, by its id.
pub type Sandboxes = BTreeMap<SandboxId, Sandbox>;

/// What an agent begins with where there is none.
pub struct Fresh {
    pub sandbox: SandboxId,
    pub session: SessionId,
    /// The account it begins on when no other is asked for.
    pub account: AccountName,
}

impl Fresh {
    pub fn on(account: AccountName) -> Fresh {
        Fresh { sandbox: SandboxId::new(), session: SessionId::new(), account }
    }
}

impl Sandbox {
    pub fn agent(&self) -> Option<&Agent> {
        match &self.program {
            Program::Agent(agent) => Some(agent),
            Program::Shell => None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.agent().is_none_or(|agent| agent.is_running)
    }

    /// Ends its program, and says whether the sandbox stays.
    fn end(&mut self) -> bool {
        match &mut self.program {
            Program::Agent(agent) => {
                agent.is_running = false;
                true
            }
            Program::Shell => false,
        }
    }
}

pub(crate) fn open_shell(sandboxes: &mut Sandboxes, id: SandboxId, workspace: Workspace) -> Result<(), Refused> {
    add(sandboxes, id, Sandbox { workspace, program: Program::Shell })
}

/// Runs the workspace's agent, begun as `fresh` if it has none.
pub(crate) fn launch(sandboxes: &mut Sandboxes, workspace: Workspace, account: Option<AccountName>, fresh: Fresh) -> Result<(), Refused> {
    let there = sandboxes.values_mut().filter(|sandbox| sandbox.workspace == workspace);
    let agent = there.filter_map(|sandbox| match &mut sandbox.program {
        Program::Agent(agent) => Some(agent),
        Program::Shell => None,
    });
    if let Some(agent) = agent.into_iter().next() {
        return agent.resume(account);
    }
    let Fresh { sandbox, session, account: default } = fresh;
    if sandboxes.values().filter_map(Sandbox::agent).any(|other| other.session == session) {
        return Err(refused!("session {session} is already another's"));
    }
    let agent = Agent { account: account.unwrap_or(default), session, is_running: true };
    add(sandboxes, sandbox, Sandbox { workspace, program: Program::Agent(agent) })
}

fn add(sandboxes: &mut Sandboxes, id: SandboxId, sandbox: Sandbox) -> Result<(), Refused> {
    if sandboxes.contains_key(&id) {
        return Err(refused!("sandbox {id} already exists"));
    }
    sandboxes.insert(id, sandbox);
    Ok(())
}

/// The sandbox's program ended. Returns the workspace it ran in.
pub(crate) fn end(sandboxes: &mut Sandboxes, id: &SandboxId) -> Result<Workspace, Refused> {
    let running = sandboxes.get(id).filter(|sandbox| sandbox.is_running());
    let workspace = running.ok_or(refused!("sandbox {id} is not open"))?.workspace.clone();
    sandboxes.retain(|other, sandbox| other != id || sandbox.end());
    Ok(workspace)
}

/// Ends everything that runs in the workspace.
pub(crate) fn end_all_in(sandboxes: &mut Sandboxes, workspace: &Workspace) {
    sandboxes.retain(|_, sandbox| sandbox.workspace != *workspace || sandbox.end());
}
