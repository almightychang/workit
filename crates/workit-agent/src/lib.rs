//! The agent programs workit runs, and all it knows of each: how to run it,
//! what it writes and reads, and the files it keeps.

mod claude;

use std::path::PathBuf;

pub use claude::Claude;
use workit_core::SessionId;

/// A conversation an agent program opens.
pub struct Opening<'a> {
    pub session: &'a SessionId,
    /// The program saved it before, and goes on with it.
    pub resumed: bool,
    /// What the agent is told about workit.
    pub guide: &'a str,
    /// What the agent reads before anything else.
    pub first: Option<&'a str>,
}

/// What a sandbox gives the agent programs in it: the files they keep, so
/// conversations can resume, and what they read from the environment.
pub struct Access {
    pub writes: Vec<PathBuf>,
    pub environment: Vec<(&'static str, String)>,
}
