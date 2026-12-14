use crate::{Launch, Project, ProjectId, SandboxId, Session, SessionId, State, Ticket, Url, WorkId};

/// What the core decided a request does: the rows the shell stores, and
/// what it does outside the database before they are committed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decision {
    pub writes: Vec<Write>,
    pub effects: Vec<Effect>,
}

/// One row put or deleted, whole.
#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    PutProject(ProjectId, Project),
    PutWork(WorkId, Ticket),
    PutSession(SessionId, Session),
    PutWorkspace(WorkId),
    DeleteWorkspace(WorkId),
    PutSandbox(SandboxId, WorkId),
    DeleteSandbox(SandboxId),
    PutRunning(SessionId, SandboxId),
    DeleteRunning(SessionId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Clone { project: ProjectId, url: Url },
    AddWorktree { project: ProjectId, work: WorkId },
    Open { sandbox: SandboxId, work: WorkId, project: ProjectId, program: Program },
    Close(SandboxId),
}

/// What an opened sandbox runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Program {
    Shell,
    Agent(Launch),
}

/// A decision being made, with the state as its writes so far leave it,
/// so each step of a request sees what the steps before it did.
pub(crate) struct Draft {
    pub state: State,
    decision: Decision,
}

impl Draft {
    pub fn new(state: &State) -> Draft {
        Draft { state: state.clone(), decision: Decision::default() }
    }

    pub fn write(&mut self, write: Write) {
        self.state.apply(&write);
        self.decision.writes.push(write);
    }

    pub fn effect(&mut self, effect: Effect) {
        self.decision.effects.push(effect);
    }

    pub fn decision(self) -> Decision {
        self.decision
    }
}
