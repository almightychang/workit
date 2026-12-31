//! What an agent is told and reads first: a Work's agent of its Work, and
//! the Desk's of the Desk.

use workit_agent::{Opening, TerminalAgent};
use workit_core::{Agent, WorkId};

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

/// The command line that has the agent go on with its conversation in
/// `folder`, resumed if its transcript was saved.
/// Given `first`, it reads that before anything else; on a new conversation,
/// given nothing, the agent of a `work` prepares to discuss it, and the
/// Desk's with no project yet greets the person.
pub fn command_line(terminal_agent: &dyn TerminalAgent, agent: &Agent, work: Option<&WorkId>, no_project: bool, folder: &str, first: Option<&str>) -> Vec<String> {
    let session = &agent.session;
    let resumed = terminal_agent.has_conversation(folder, session);
    let (guide, start) = match work {
        Some(id) => (GUIDE.replace("{work}", &id.to_string()).replace("{branch}", &id.branch()), Some(START.replace("{work}", &id.to_string()))),
        None => (DESK_GUIDE.into(), no_project.then(|| WELCOME.into())),
    };
    let start = start.filter(|_| !resumed);
    terminal_agent.command_line(&Opening { session, resumed, guide: &guide, first: first.or(start.as_deref()) })
}
