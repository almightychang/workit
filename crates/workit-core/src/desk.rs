//! The Desk: the agent a person creates, moves and delegates Works with. It
//! belongs to no Work, and its workspace is always open.

use crate::Workspace;

pub fn workspace() -> Workspace {
    "desk".into()
}
