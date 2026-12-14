use std::collections::{BTreeMap, BTreeSet};

use crate::{Project, ProjectId, ProjectName, Refused, SandboxId, SessionId, WorkId, Works, refused};

/// What the server knows. An action changes it, or refuses and is thrown
/// away; the shell stores what changed and makes the disk and the sandboxes
/// follow it.
///
/// A Work is Active while it has a workspace. A sandbox runs one program in
/// a workspace, an agent session or a person's shell, and closes when that
/// program ends. A finished Work is released once nothing holds it, and its
/// folder is left for the disk to collect.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub limit: usize,
    pub projects: BTreeMap<ProjectId, Project>,
    pub works: Works,
    pub sessions: BTreeMap<SessionId, Session>,
    pub workspaces: BTreeSet<WorkId>,
    pub sandboxes: BTreeMap<SandboxId, WorkId>,
    pub running: BTreeMap<SessionId, SandboxId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Session {
    pub work: WorkId,
    /// It was running when the host died.
    pub awaiting_restore: bool,
}

impl State {
    pub fn project_named(&self, name: &ProjectName) -> Option<ProjectId> {
        self.projects.iter().find(|(_, project)| &project.name == name).map(|(&id, _)| id)
    }

    pub fn project_of(&self, id: WorkId) -> Result<ProjectId, Refused> {
        self.works.ticket(id)?.project.ok_or(refused!("{id} has no project to make a workspace from"))
    }

    pub fn is_idle(&self, id: WorkId) -> bool {
        self.running.keys().all(|session| self.sessions[session].work != id)
    }

    pub fn sandboxes_of(&self, id: WorkId) -> impl Iterator<Item = &SandboxId> {
        self.sandboxes.iter().filter(move |(_, work)| **work == id).map(|(sandbox, _)| sandbox)
    }

    /// Kept from release by an open sandbox or a session waiting to resume.
    pub fn is_held(&self, id: WorkId) -> bool {
        self.sandboxes_of(id).next().is_some()
            || self.sessions.values().any(|session| session.work == id && session.awaiting_restore)
    }
}
