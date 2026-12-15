//! What a request may ask of the state: each of the core's actions, as
//! data. An action that changes a Work carries the text of the version it
//! adds, so no Work changes without one; a look at a watched page adds what
//! changed on it.

use std::collections::BTreeMap;

use workit_core::watch::{self, Change, Snapshot};
use workit_core::{Actor, Agent, Project, ProjectId, Refused, SandboxId, SessionId, State, Url, Work, WorkId, project, work, workspace};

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
    Link { work: WorkId, page: Url },
    Unlink { work: WorkId, page: Url },
    /// What a watched page was found to be.
    Observe { page: Url, snapshot: Snapshot },
}

/// What a request keeps besides the state, for good.
pub(crate) enum Record {
    Nothing,
    Version(WorkId, Text),
    Changes(Url, Vec<Change>),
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
            Action::Observe { page, snapshot } => {
                let changes = watch::observe(state, page.clone(), snapshot);
                return Ok(Record::Changes(page, changes));
            }
            Action::AddProject { id, project } => project::add(state, id, project)?,
            Action::Release(id) => workspace::release(state, id)?,
            Action::OpenShell { sandbox, work } => workspace::open(state, sandbox, work)?,
            Action::Launch { agent, sandbox, fresh } => workspace::launch(state, agent, sandbox, fresh)?,
            Action::Stop(agent) => workspace::stop(state, agent)?,
            Action::Close(sandbox) => workspace::close(state, sandbox)?,
            Action::Restart { sandboxes } => workspace::restart(state, sandboxes)?,
            Action::Link { work, page } => watch::link(state, work, page)?,
            Action::Unlink { work, page } => watch::unlink(state, work, page)?,
        }
        Ok(Record::Nothing)
    }
}
