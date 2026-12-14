use std::collections::{BTreeMap, BTreeSet};

use crate::{Project, ProjectId, ProjectName, Refused, SandboxId, SessionId, WorkId, Works, Write, refused};

/// What the server knows, as a request finds it. The core only reads it;
/// the shell changes it by storing the writes the core decides on.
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

    pub(crate) fn apply(&mut self, write: &Write) {
        match write.clone() {
            Write::PutProject(id, project) => {
                self.projects.insert(id, project);
            }
            Write::PutWork(id, ticket) => self.works.insert(id, ticket),
            Write::PutSession(id, session) => {
                self.sessions.insert(id, session);
            }
            Write::PutWorkspace(id) => {
                self.workspaces.insert(id);
            }
            Write::DeleteWorkspace(id) => {
                self.workspaces.remove(&id);
            }
            Write::PutSandbox(sandbox, id) => {
                self.sandboxes.insert(sandbox, id);
            }
            Write::DeleteSandbox(sandbox) => {
                self.sandboxes.remove(&sandbox);
            }
            Write::PutRunning(session, sandbox) => {
                self.running.insert(session, sandbox);
            }
            Write::DeleteRunning(session) => {
                self.running.remove(&session);
            }
        }
    }
}
