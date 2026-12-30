//! An agent, and what runs in a sandbox: an agent, or a person's shell in a
//! Work's workspace.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Account, AgentId, SandboxId, SessionId, WorkId};

/// Works on one account in one workspace for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub workspace: Workspace,
    pub account: Account,
    /// The conversation it goes on with.
    pub session: SessionId,
    /// The sandbox it runs in; none while it does not run.
    pub sandbox: Option<SandboxId>,
}

/// Where an agent works: a Work's worktree, or the Desk, a folder that
/// belongs to no Work, where a person's agent creates, moves and delegates
/// Works. It goes by its Work's id, or `desk`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Workspace {
    Work(WorkId),
    Desk,
}

const DESK: &str = "desk";

impl Workspace {
    /// The Work it is of; none for the Desk.
    pub fn work(&self) -> Option<&WorkId> {
        match self {
            Workspace::Work(id) => Some(id),
            Workspace::Desk => None,
        }
    }
}

impl From<Option<WorkId>> for Workspace {
    fn from(work: Option<WorkId>) -> Workspace {
        work.map_or(Workspace::Desk, Workspace::Work)
    }
}

impl fmt::Display for Workspace {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Workspace::Work(id) => write!(f, "{id}"),
            Workspace::Desk => f.write_str(DESK),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Program {
    Agent(AgentId),
    Shell(WorkId),
}
