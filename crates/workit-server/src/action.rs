//! What a request may ask of the state: each of the core's actions, as
//! data. An action that changes a Work carries the text of the version it
//! adds, so no Work changes without one; a look at a watched thread adds what
//! changed on it; a document written carries its text.
//!
//! Here agents and forges meet the Inbox: a Work's agent that ends a turn,
//! news told to it and a finish bring news in; a person who sees its agent
//! or stops it checks it.

use std::collections::BTreeMap;

use jiff::Timestamp;
use workit_core::document::{self, Reference};
use workit_core::inbox::{self, News};
use workit_core::watch::{self, Change, Snapshot};
use workit_core::{Actor, Agent, Program, Project, ProjectId, Refused, SandboxId, SessionId, State, Url, Work, WorkId, project, refused, work, workspace};

use crate::store::Text;

pub enum Action {
    AddProject { id: ProjectId, project: Project },
    CreateWork { id: WorkId, work: Work, text: Text },
    Apply { actor: Actor, id: WorkId, work: Work, text: Text },
    Release(WorkId),
    OpenShell { sandbox: SandboxId, work: WorkId },
    Launch { agent: Agent, sandbox: SandboxId, fresh: SessionId },
    Stop(Agent),
    /// The sandbox's program ended.
    Close(SandboxId),
    /// The server came back: every agent that was running runs again, each
    /// in the new sandbox given for it.
    Restart { sandboxes: BTreeMap<Agent, SandboxId> },
    Link { work: WorkId, thread: Url },
    Unlink { work: WorkId, thread: Url },
    /// What a watched thread was found to be.
    Observe { thread: Url, snapshot: Snapshot },
    /// The Work is through with its threads; it keeps its text.
    Finish { id: WorkId, at: Timestamp },
    /// A person sets the Work's news aside.
    Dismiss(WorkId),
    /// The agent in the sandbox ended a turn.
    TurnEnded { sandbox: SandboxId, at: Timestamp },
    /// The Work's agent is told what changed on its threads.
    Tell { work: WorkId, updates: Vec<(Url, Change)>, at: Timestamp },
    /// A person sees the sandbox's agent.
    See(SandboxId),
    /// The document holds this text from now on, or is removed with none.
    Document { actor: Actor, document: Reference, text: Option<String> },
}

/// What a request keeps besides the state, for good.
pub(crate) enum Record {
    Nothing,
    Version(WorkId, Text),
    Changes(Url, Vec<Change>),
    Document(Reference, String),
}

impl Action {
    /// Changes the state as the core decides, and returns what else the
    /// request keeps.
    pub(crate) fn run(self, state: &mut State) -> Result<Record, Refused> {
        match self {
            Action::CreateWork { id, work, text } => {
                work::create(state, id.clone(), work)?;
                return Ok(Record::Version(id, text));
            }
            Action::Apply { actor, id, work, text } => {
                work::apply(state, &actor, id.clone(), work)?;
                return Ok(Record::Version(id, text));
            }
            Action::Finish { id, at } => {
                let merged = watch::finish(state, id.clone())?;
                inbox::notify(&mut state.inbox, id, News::Finished(merged), at);
            }
            Action::Document { actor, document, text: Some(text) } => {
                document::write(state, &actor, document.clone())?;
                return Ok(Record::Document(document, text));
            }
            Action::Document { actor, document, text: None } => document::delete(state, &actor, &document)?,
            Action::Observe { thread, snapshot } => {
                let changes = watch::observe(state, thread.clone(), snapshot);
                return Ok(Record::Changes(thread, changes));
            }
            Action::AddProject { id, project } => project::add(state, id, project)?,
            Action::Release(id) => workspace::release(state, id)?,
            Action::OpenShell { sandbox, work } => workspace::open(state, sandbox, work)?,
            Action::Launch { agent, sandbox, fresh } => workspace::launch(state, agent, sandbox, fresh)?,
            Action::Stop(agent) => {
                workspace::stop(state, agent.clone())?;
                if let Agent::Work(work) = agent {
                    inbox::dismiss(&mut state.inbox, &work);
                }
            }
            Action::Close(sandbox) => workspace::close(state, sandbox)?,
            Action::Restart { sandboxes } => workspace::restart(state, sandboxes)?,
            Action::Link { work, thread } => watch::link(state, work, thread)?,
            Action::Unlink { work, thread } => watch::unlink(state, work, thread)?,
            Action::Dismiss(id) => {
                if !inbox::dismiss(&mut state.inbox, &id) {
                    return Err(refused!("{id} is not in the Inbox"));
                }
            }
            Action::TurnEnded { sandbox, at } => {
                if let Some(work) = work_of(state, &sandbox) {
                    inbox::notify(&mut state.inbox, work, News::TurnEnded, at);
                }
            }
            Action::Tell { work, updates, at } => {
                watch::told(state, &work)?;
                inbox::notify(&mut state.inbox, work, News::Changed(updates), at);
            }
            Action::See(sandbox) => {
                if let Some(work) = work_of(state, &sandbox) {
                    inbox::dismiss(&mut state.inbox, &work);
                }
            }
        }
        Ok(Record::Nothing)
    }
}

/// The Work whose agent runs in the sandbox; none for the Desk or a shell.
fn work_of(state: &State, sandbox: &SandboxId) -> Option<WorkId> {
    match state.program_in(sandbox)? {
        Program::Agent(Agent::Work(work)) => Some(work),
        _ => None,
    }
}
