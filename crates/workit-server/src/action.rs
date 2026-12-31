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
    Launch { work: WorkId, account: Option<AccountName>, fresh: Fresh },
    LaunchDesk(Fresh),
    Stop(WorkId),
    SandboxExited(SandboxId),
    ServerRestarted { lost: BTreeSet<SandboxId> },
    Link { work: WorkId, thread: Url },
    Unlink { work: WorkId, thread: Url },
    ThreadObserved { thread: Url, snapshot: Snapshot },
    Finish { id: WorkId, at: Timestamp },
    Dismiss(WorkId),
    TurnEnded { sandbox: SandboxId, at: Timestamp },
    ThreadsChanged { work: WorkId, updates: Vec<(Url, Change)>, at: Timestamp },
    Attend(SandboxId),
    Document { actor: Actor, document: Reference, text: Option<String> },
}

pub(crate) enum Record {
    Nothing,
    Version(WorkId, Text),
    Changes(Url, Vec<Change>),
    Document(Reference, String),
}

impl Action {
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

fn work_of(state: &State, sandbox: &SandboxId) -> Option<WorkId> {
    let sandbox = state.running(sandbox).ok()?;
    sandbox.agent()?;
    state.work_in(&sandbox.workspace).cloned()
}
