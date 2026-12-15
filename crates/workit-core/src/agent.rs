//! What runs in a sandbox: an agent, a Work's or the Desk, or a person's
//! shell in a Work's workspace.

use std::fmt;
use std::str::FromStr;

use crate::WorkId;

/// An agent with a conversation of its own: a Work's, or the Desk, the one
/// that belongs to no Work, which a person talks to to create, move and
/// delegate Works. It goes by its Work's id, or `desk`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Agent {
    Work(WorkId),
    Desk,
}

const DESK: &str = "desk";

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Agent::Work(id) => write!(f, "{id}"),
            Agent::Desk => f.write_str(DESK),
        }
    }
}

impl From<&str> for Agent {
    fn from(text: &str) -> Agent {
        if text == DESK { Agent::Desk } else { Agent::Work(text.into()) }
    }
}

impl FromStr for Agent {
    type Err = std::convert::Infallible;

    fn from_str(text: &str) -> Result<Agent, Self::Err> {
        Ok(text.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Program {
    Agent(Agent),
    Shell(WorkId),
}

impl Program {
    /// The Work whose workspace it runs in; none for the Desk.
    pub fn work(&self) -> Option<&WorkId> {
        match self {
            Program::Agent(Agent::Work(id)) | Program::Shell(id) => Some(id),
            Program::Agent(Agent::Desk) => None,
        }
    }
}
