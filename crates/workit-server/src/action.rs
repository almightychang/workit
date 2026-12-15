//! What a request may ask of the state: each of the core's actions, as
//! data. An action that changes a Work carries the text of the version it
//! adds, so no Work changes without one.

use std::collections::BTreeMap;

use workit_core::{Actor, Agent, Project, ProjectId, Refused, SandboxId, SessionId, State, Work, WorkId, project, work, workspace};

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
}

impl Action {
    /// Changes the state as the core decides, and returns the Work and text
    /// of the version this adds, if it changed a Work.
    pub(crate) fn run(self, state: &mut State) -> Result<Option<(WorkId, Text)>, Refused> {
        match self {
            Action::CreateWork { id, work, text } => {
                work::create(state, id.clone(), work)?;
                return Ok(Some((id, text)));
            }
            Action::Apply { actor, id, work, text } => {
                work::apply(state, &actor, id.clone(), work)?;
                return Ok(Some((id, text)));
            }
            Action::AddProject { id, project } => project::add(state, id, project)?,
            Action::Release(id) => workspace::release(state, id)?,
            Action::OpenShell { sandbox, work } => workspace::open(state, sandbox, work)?,
            Action::Launch { agent, sandbox, fresh } => workspace::launch(state, agent, sandbox, fresh)?,
            Action::Stop(agent) => workspace::stop(state, agent)?,
            Action::Close(sandbox) => workspace::close(state, sandbox)?,
            Action::Restart { sandboxes } => workspace::restart(state, sandboxes)?,
        }
        Ok(None)
    }
}
