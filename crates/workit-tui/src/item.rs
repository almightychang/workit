//! What each view shows of a Work, and what a person may do with it there.
//! The footer names these acts and a key runs one only if it is among them,
//! so what the TUI offers and what it does cannot part.

use ratatui::crossterm::event::KeyCode;
use workit_protocol::{Line, ProgramStatus};

/// What a person may do with an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Takes the Work out of the Inbox until something new comes in.
    Dismiss,
    Interact,
    /// Starts the agent again on its conversation.
    Resume,
    Delegate,
    /// Stops the agent, asking first while it works.
    Pause { working: bool },
    /// Drops the workspace, keeping the branch.
    Release,
}

impl Act {
    pub fn key(self) -> KeyCode {
        match self {
            Act::Interact | Act::Resume | Act::Delegate => KeyCode::Enter,
            Act::Dismiss => KeyCode::Esc,
            Act::Pause { .. } => KeyCode::Char('d'),
            Act::Release => KeyCode::Char('x'),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Act::Dismiss => "dismiss",
            Act::Interact => "interact",
            Act::Resume => "resume",
            Act::Delegate => "delegate",
            Act::Pause { .. } => "pause",
            Act::Release => "release workspace",
        }
    }
}

/// A Work with news in the Inbox for a person.
pub struct InboxItem {
    pub finished: bool,
    pub agent: Option<bool>,
    pub conversation: bool,
}

impl InboxItem {
    pub fn acts(&self) -> Vec<Act> {
        let look = match (self.agent, self.finished) {
            (Some(working), _) => vec![Act::Interact, Act::Pause { working }],
            (None, true) => Vec::new(),
            (None, false) => vec![start(self.conversation)],
        };
        [look, vec![Act::Dismiss]].concat()
    }
}

/// A Work on the board.
pub struct WorkItem {
    pub finished: bool,
    pub agent: Option<bool>,
    pub workspace: bool,
    pub conversation: bool,
}

impl WorkItem {
    pub fn acts(&self) -> Vec<Act> {
        match (self.agent, self.finished, self.workspace) {
            (Some(working), _, _) => vec![Act::Interact, Act::Pause { working }],
            (None, true, _) => Vec::new(),
            (None, false, true) => vec![start(self.conversation), Act::Release],
            (None, false, false) => vec![start(self.conversation)],
        }
    }
}

/// A Work holding a workspace, with or without its agent.
pub struct AgentItem {
    pub agent: Option<bool>,
    pub conversation: bool,
}

impl AgentItem {
    pub fn acts(&self) -> Vec<Act> {
        match self.agent {
            Some(working) => vec![Act::Interact, Act::Pause { working }],
            None => vec![start(self.conversation), Act::Release],
        }
    }
}

fn start(conversation: bool) -> Act {
    if conversation { Act::Resume } else { Act::Delegate }
}

/// Whether the Work's agent runs, and if so whether it is working.
pub fn agent(line: &Line) -> Option<bool> {
    line.agent.as_ref().map(|agent| agent.status.as_ref().is_some_and(|report| report.status == ProgramStatus::Working))
}

impl From<&Line> for WorkItem {
    fn from(line: &Line) -> WorkItem {
        WorkItem { finished: line.status.is_finished(), agent: agent(line), workspace: line.workspace.is_some(), conversation: line.conversation }
    }
}

impl From<&Line> for AgentItem {
    fn from(line: &Line) -> AgentItem {
        AgentItem { agent: agent(line), conversation: line.conversation }
    }
}

impl InboxItem {
    pub fn of(line: &Line) -> Option<InboxItem> {
        line.inbox.as_ref().map(|_| InboxItem { finished: line.status.is_finished(), agent: agent(line), conversation: line.conversation })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_offers_what_a_person_may_do_with_it_there() {
        let idle = Some(false);
        let work = |finished, agent, workspace, conversation| WorkItem { finished, agent, workspace, conversation }.acts();
        assert_eq!(work(false, None, false, false), [Act::Delegate]);
        assert_eq!(work(false, None, true, true), [Act::Resume, Act::Release]);
        assert_eq!(work(false, idle, true, true), [Act::Interact, Act::Pause { working: false }]);
        assert_eq!(work(true, None, false, true), [], "a finished Work offers nothing");
        assert_eq!(work(true, idle, true, true), [Act::Interact, Act::Pause { working: false }], "its agent may still run");

        let inbox = |finished, agent| InboxItem { finished, agent, conversation: true }.acts();
        assert_eq!(inbox(true, None), [Act::Dismiss]);
        assert_eq!(inbox(true, idle), [Act::Interact, Act::Pause { working: false }, Act::Dismiss], "its agent may still run");
        assert_eq!(inbox(false, Some(true)), [Act::Interact, Act::Pause { working: true }, Act::Dismiss]);
        assert_eq!(inbox(false, None), [Act::Resume, Act::Dismiss]);

        assert_eq!(AgentItem { agent: None, conversation: true }.acts(), [Act::Resume, Act::Release]);
    }

    #[test]
    fn an_act_names_its_key_as_a_person_presses_it() {
        assert_eq!(Act::Dismiss.key().to_string(), "Esc");
        assert_eq!(Act::Pause { working: false }.key().to_string(), "d");
    }
}
