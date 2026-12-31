//! What a request may ask of the state: each of the core's actions, as
//! data. An action that changes a Work carries the text of the version it
//! adds, so no Work changes without one; a look at a watched thread adds what
//! changed on it; a document written carries its text.
//!
//! Here agents and forges meet the Inbox: a Work's agent that ends a turn,
//! changes on its threads and a finish bring news in; a person who attends
//! to its agent or stops it checks it.

use std::collections::BTreeSet;

use jiff::Timestamp;
use workit_core::document::{self, Reference};
use workit_core::inbox::{self, News};
use workit_core::watch::{self, Change, Snapshot};
use workit_core::{AccountName, Actor, Fresh, Project, ProjectId, Refused, SandboxId, State, Url, Work, WorkId, lifecycle, project, refused, work};

use crate::store::Text;

pub enum Action {
    AddProject { id: ProjectId, project: Project },
    CreateWork { id: WorkId, work: Work, text: Text },
    Apply { actor: Actor, id: WorkId, work: Work, text: Text },
    Release(WorkId),
    OpenShell { sandbox: SandboxId, work: WorkId },
    /// Runs the Work's agent, begun as `fresh` if it has none, on the
    /// account asked for, if one is.
    Launch { work: WorkId, account: Option<AccountName>, fresh: Fresh },
    LaunchDesk(Fresh),
    /// A person stops the Work's agent.
    Stop(WorkId),
    /// The sandbox's program ended.
    SandboxExited(SandboxId),
    /// The server came back: every agent that was running runs again, but
    /// the `lost` ones, whose account is no longer there.
    ServerRestarted { lost: BTreeSet<SandboxId> },
    Link { work: WorkId, thread: Url },
    Unlink { work: WorkId, thread: Url },
    /// What a watched thread was found to be.
    ThreadObserved { thread: Url, snapshot: Snapshot },
    /// The Work is through with its threads; it keeps its text.
    Finish { id: WorkId, at: Timestamp },
    /// A person sets the Work's news aside.
    Dismiss(WorkId),
    /// The agent in the sandbox ended a turn.
    TurnEnded { sandbox: SandboxId, at: Timestamp },
    /// What changed on the Work's threads, for its agent to hear.
    ThreadsChanged { work: WorkId, updates: Vec<(Url, Change)>, at: Timestamp },
    /// A person attends to the sandbox's agent.
    Attend(SandboxId),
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
                inbox::post(&mut state.inbox, id, News::WorkFinished(merged), at);
            }
            Action::Document { actor, document, text: Some(text) } => {
                document::write(state, &actor, document.clone())?;
                return Ok(Record::Document(document, text));
            }
            Action::Document { actor, document, text: None } => document::delete(state, &actor, &document)?,
            Action::ThreadObserved { thread, snapshot } => {
                let changes = watch::observe(state, thread.clone(), snapshot);
                return Ok(Record::Changes(thread, changes));
            }
            Action::AddProject { id, project } => project::add(state, id, project)?,
            Action::Release(id) => lifecycle::release(state, &id)?,
            Action::OpenShell { sandbox, work } => lifecycle::open_shell(state, sandbox, &work)?,
            Action::Launch { work, account, fresh } => lifecycle::launch(state, &work, account, fresh)?,
            Action::LaunchDesk(fresh) => lifecycle::launch_desk(state, fresh)?,
            Action::Stop(work) => {
                lifecycle::stop(state, &work)?;
                inbox::dismiss(&mut state.inbox, &work);
            }
            Action::SandboxExited(sandbox) => lifecycle::exited(state, &sandbox)?,
            Action::ServerRestarted { lost } => lifecycle::restart(state, &lost),
            Action::Link { work, thread } => watch::link(state, work, thread)?,
            Action::Unlink { work, thread } => watch::unlink(state, work, thread)?,
            Action::Dismiss(id) => {
                if !inbox::dismiss(&mut state.inbox, &id) {
                    return Err(refused!("{id} is not in the Inbox"));
                }
            }
            Action::TurnEnded { sandbox, at } => {
                if let Some(work) = work_of(state, &sandbox) {
                    inbox::post(&mut state.inbox, work, News::Replied, at);
                }
            }
            Action::ThreadsChanged { work, updates, at } => {
                watch::answered(state, &work)?;
                inbox::post(&mut state.inbox, work, News::ThreadsChanged(updates), at);
            }
            Action::Attend(sandbox) => {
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
    let sandbox = state.running(sandbox).ok()?;
    sandbox.agent()?;
    state.work_in(&sandbox.workspace).cloned()
}
