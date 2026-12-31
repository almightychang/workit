//! What an agent is told and reads first: a Work's agent of its Work, and
//! the Desk's of the Desk.

use workit_agent::{Agent, Opening};
use workit_core::{Refused, WorkId};

/// What a Work's agent is told about workit on every launch, for its Work `{work}`
/// on `{branch}`.
const GUIDE: &str = include_str!("agent.md");
/// What a Work's agent reads first when its Work is delegated: prepare to
/// discuss and design it.
const START: &str = include_str!("start.md");
/// What the Desk reads first on a new conversation while there is no
/// project: greet a person new to workit and ask what to work on.
const WELCOME: &str = include_str!("welcome.md");
/// What the Desk is told on every launch, and by `workit me`.
pub const DESK_GUIDE: &str = include_str!("desk.md");

/// The words that have the agent go on with its conversation in `folder`.
/// Given `first`, it reads that before anything else; given nothing, on a new
/// conversation the agent of a `work` prepares to discuss it, and the Desk's
/// with no project yet greets the person.
pub fn command(agent: &dyn Agent, work: Option<&WorkId>, no_project: bool, folder: &str, first: Option<&str>) -> Result<Vec<String>, Refused> {
    let (guide, greeting) = match work {
        Some(id) => (GUIDE.replace("{work}", id.as_str()).replace("{branch}", &id.branch()), Some(START.replace("{work}", id.as_str()))),
        None => (DESK_GUIDE.into(), no_project.then(|| WELCOME.into())),
    };
    agent.interactive_command(&Opening { folder, guide: &guide, first, greeting: greeting.as_deref() })
}
