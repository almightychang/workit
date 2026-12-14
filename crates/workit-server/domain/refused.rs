use crate::domain::{Problem, ProjectId, ProjectName, SandboxId, SessionId, WorkId};

/// Why the server turned a request down; a refused request changes nothing.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Refused {
    #[error("no project {0}")]
    UnknownProject(ProjectId),
    #[error("project {0} already exists")]
    ProjectExists(ProjectId),
    #[error("another project is named {0}")]
    NameTaken(ProjectName),
    #[error("{0} has no project to make a workspace from")]
    NoProject(WorkId),
    #[error("{0} has a workspace; it stays in its project until released")]
    ProjectFixed(WorkId),
    #[error("no Work {0}")]
    UnknownWork(WorkId),
    #[error("Work {0} already exists")]
    WorkExists(WorkId),
    #[error("{0} is finished; reopen it first")]
    Finished(WorkId),
    #[error("{}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    Malformed(Vec<Problem>),
    #[error("a session is running in {0}; change it from one of its sandboxes")]
    Locked(WorkId),
    #[error("a session is already running in {0}")]
    Busy(WorkId),
    #[error("{limit} Works are already active")]
    LimitReached { limit: usize },
    #[error("{0} already has a workspace")]
    WorkspaceExists(WorkId),
    #[error("{0} has no workspace")]
    NoWorkspace(WorkId),
    #[error("no sandbox {0}")]
    UnknownSandbox(SandboxId),
    #[error("sandbox {0} is already open")]
    SandboxExists(SandboxId),
    #[error("no session {0}")]
    UnknownSession(SessionId),
    #[error("session {0} already exists")]
    SessionExists(SessionId),
    #[error("session {session} belongs to {work}")]
    OtherWork { session: SessionId, work: WorkId },
    #[error("session {0} is not running")]
    NotRunning(SessionId),
    #[error("session {0} is not waiting to be restored")]
    NotPending(SessionId),
}
