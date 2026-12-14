use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use rand::RngExt;

use crate::{Project, ProjectId, ProjectName, Refused, Ticket, WorkId, Works, refused};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SandboxId(String);

/// The agent's own id for a conversation, as `claude --resume` takes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(String);

macro_rules! text_id {
    ($id:ident) => {
        impl From<&str> for $id {
            fn from(text: &str) -> $id {
                $id(text.to_owned())
            }
        }

        impl fmt::Display for $id {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

/// Where a project is cloned from, as `git clone` takes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Url(String);

text_id!(SandboxId);
text_id!(SessionId);
text_id!(Url);

impl SandboxId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> SandboxId {
        const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let mut rng = rand::rng();
        SandboxId((0..8).map(|_| char::from(ALPHABET[rng.random_range(..ALPHABET.len())])).collect())
    }
}

impl SessionId {
    /// A new conversation's id, in the form `claude --session-id` takes.
    #[allow(clippy::new_without_default)]
    pub fn new() -> SessionId {
        SessionId(uuid::Uuid::new_v4().to_string())
    }
}

/// Where a request comes from, as the request itself says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Outside,
    Inside(SandboxId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Start(SessionId),
    Resume(SessionId),
}

/// The server's database.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Db {
    pub projects: BTreeMap<ProjectId, Project>,
    pub works: Works,
    pub sessions: BTreeMap<SessionId, WorkId>,
    pub to_restore: BTreeSet<SessionId>,
}

impl Db {
    pub fn project_named(&self, name: &ProjectName) -> Option<ProjectId> {
        self.projects.iter().find(|(_, project)| &project.name == name).map(|(&id, _)| id)
    }
}

/// What exists on disk and in the host.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Host {
    pub workspaces: BTreeSet<WorkId>,
    pub sandboxes: BTreeMap<SandboxId, WorkId>,
    pub running: BTreeMap<SessionId, SandboxId>,
}

/// One step of what a request did. Every change to the server goes through
/// one, so whoever stores the server can replay exactly the same steps.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    AddProject(ProjectId, Project),
    RenameProject(ProjectId, ProjectName),
    CreateWork(WorkId, Ticket),
    SetTicket(WorkId, Ticket),
    RecordSession(SessionId, WorkId),
    AwaitRestore(SessionId),
    StopAwaiting(SessionId),
    CreateWorkspace(WorkId),
    RemoveWorkspace(WorkId),
    OpenSandbox(SandboxId, WorkId),
    /// Ends the session running in it.
    CloseSandbox(SandboxId),
    Run(SessionId, SandboxId),
}

/// Owns the database and the host, and handles one request at a time. A
/// request either is refused and changes nothing, or returns the changes it
/// made.
///
/// A Work is Active while it has a workspace. A sandbox runs one program in
/// a workspace, an agent session or a person's shell, and closes when that
/// program ends. A finished Work is released once its sandboxes are closed,
/// and its folder is left for the disk to collect.
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    limit: usize,
    db: Db,
    host: Host,
}

type Changes = Result<Vec<Change>, Refused>;

impl Server {
    pub fn new(limit: usize) -> Server {
        Server::from_state(limit, Db::default(), Host::default())
    }

    pub fn from_state(limit: usize, db: Db, host: Host) -> Server {
        Server { limit, db, host }
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    // ---- Project ----

    pub fn add_project(&mut self, id: ProjectId, project: Project) -> Changes {
        if self.db.projects.contains_key(&id) {
            return Err(refused!("project {id} already exists"));
        }
        self.check_name_free(&project.name)?;
        let mut changes = Vec::new();
        self.record(&mut changes, Change::AddProject(id, project));
        Ok(changes)
    }

    pub fn rename_project(&mut self, id: ProjectId, name: ProjectName) -> Changes {
        self.check_known(&Some(id))?;
        if self.db.projects[&id].name != name {
            self.check_name_free(&name)?;
        }
        let mut changes = Vec::new();
        self.record(&mut changes, Change::RenameProject(id, name));
        Ok(changes)
    }

    // ---- Work ----

    pub fn create_work(&mut self, id: WorkId, ticket: Ticket) -> Changes {
        self.check_known(&ticket.project)?;
        self.db.works.accepts_new(id, &ticket)?;
        let mut changes = Vec::new();
        self.record(&mut changes, Change::CreateWork(id, ticket));
        Ok(changes)
    }

    /// While a session runs, only the Work's own sandboxes may change its
    /// ticket, and while it has a workspace it stays in its project.
    /// Finishing it releases the Work if nothing holds it.
    pub fn apply(&mut self, actor: &Actor, id: WorkId, ticket: Ticket) -> Changes {
        let moves = self.db.works.ticket(id)?.project != ticket.project;
        if !self.is_idle(id) && !self.is_inside(actor, id) {
            return Err(refused!("a session is running in {id}; change it from one of its sandboxes"));
        }
        self.check_known(&ticket.project)?;
        if moves && self.host.workspaces.contains(&id) {
            return Err(refused!("{id} has a workspace; it stays in its project until released"));
        }
        self.db.works.accepts(id, &ticket)?;
        let mut changes = Vec::new();
        self.record(&mut changes, Change::SetTicket(id, ticket));
        self.settle(&mut changes, id);
        Ok(changes)
    }

    // ---- Workspace ----

    pub fn create_workspace(&mut self, id: WorkId) -> Changes {
        self.check_creatable(id)?;
        let mut changes = Vec::new();
        self.record(&mut changes, Change::CreateWorkspace(id));
        Ok(changes)
    }

    /// Closes the Work's sandboxes, ending their sessions, and ends its
    /// workspace.
    pub fn delete_workspace(&mut self, id: WorkId) -> Changes {
        self.check_active(id)?;
        let mut changes = Vec::new();
        self.release(&mut changes, id);
        Ok(changes)
    }

    // ---- Sandbox ----

    /// Opens a shell for a person.
    pub fn open_sandbox(&mut self, sandbox: SandboxId, id: WorkId) -> Changes {
        self.check_closed(&sandbox)?;
        self.check_active(id)?;
        let mut changes = Vec::new();
        self.record(&mut changes, Change::OpenSandbox(sandbox, id));
        Ok(changes)
    }

    pub fn close_sandbox(&mut self, sandbox: &SandboxId) -> Changes {
        let id = *self.host.sandboxes.get(sandbox).ok_or_else(|| refused!("no sandbox {sandbox}"))?;
        let mut changes = Vec::new();
        self.record(&mut changes, Change::CloseSandbox(sandbox.clone()));
        self.settle(&mut changes, id);
        Ok(changes)
    }

    // ---- Session ----

    /// The agent exits or a person stops it; its sandbox closes with it.
    pub fn stop(&mut self, session: &SessionId) -> Changes {
        let sandbox = self.host.running.get(session).ok_or_else(|| refused!("session {session} is not running"))?;
        self.close_sandbox(&sandbox.clone())
    }

    // ---- what a person asks for ----

    /// Creates the workspace if needed, opens a sandbox and starts or
    /// resumes a session in it.
    pub fn launch(&mut self, id: WorkId, sandbox: SandboxId, launch: Launch) -> Changes {
        let exists = self.host.workspaces.contains(&id);
        if !exists {
            self.check_creatable(id)?;
        }
        self.check_idle(id)?;
        self.check_closed(&sandbox)?;
        match &launch {
            Launch::Start(session) => self.check_new(session)?,
            Launch::Resume(session) => {
                let owner = *self.db.sessions.get(session).ok_or_else(|| refused!("no session {session}"))?;
                if owner != id {
                    return Err(refused!("session {session} belongs to {owner}"));
                }
            }
        }
        let mut changes = Vec::new();
        if !exists {
            self.record(&mut changes, Change::CreateWorkspace(id));
        }
        let session = match launch {
            Launch::Start(session) | Launch::Resume(session) => session,
        };
        self.run(&mut changes, session, sandbox, id);
        Ok(changes)
    }

    /// Resumes a session that was running when the host died. A session
    /// whose Work has no usable workspace, or is busy, stops waiting and is
    /// left for a person to launch again.
    pub fn restore(&mut self, session: &SessionId, sandbox: SandboxId) -> Changes {
        if !self.db.to_restore.contains(session) {
            return Err(refused!("session {session} is not waiting to be restored"));
        }
        self.check_closed(&sandbox)?;
        let id = self.db.sessions[session];
        let resumable = self.host.workspaces.contains(&id) && self.is_idle(id);
        let mut changes = Vec::new();
        self.record(&mut changes, Change::StopAwaiting(session.clone()));
        if resumable {
            self.run(&mut changes, session.clone(), sandbox, id);
        } else {
            self.settle(&mut changes, id);
        }
        Ok(changes)
    }

    // ---- what happens around the server ----

    /// The host died and the server came back: every sandbox is gone, the
    /// sessions that were running wait to be restored, and what can be
    /// released now is.
    pub fn host_dies(&mut self) -> Vec<Change> {
        let mut changes = Vec::new();
        let running: Vec<SessionId> = self.host.running.keys().cloned().collect();
        for session in running {
            self.record(&mut changes, Change::AwaitRestore(session));
        }
        let sandboxes: Vec<SandboxId> = self.host.sandboxes.keys().cloned().collect();
        for sandbox in sandboxes {
            self.record(&mut changes, Change::CloseSandbox(sandbox));
        }
        let active: Vec<WorkId> = self.host.workspaces.iter().copied().collect();
        for id in active {
            self.settle(&mut changes, id);
        }
        changes
    }

    // ---- rules ----

    fn is_idle(&self, id: WorkId) -> bool {
        self.host.running.keys().all(|session| self.db.sessions[session] != id)
    }

    fn is_inside(&self, actor: &Actor, id: WorkId) -> bool {
        matches!(actor, Actor::Inside(sandbox) if self.host.sandboxes.get(sandbox) == Some(&id))
    }

    fn sandboxes_of(&self, id: WorkId) -> impl Iterator<Item = &SandboxId> {
        self.host.sandboxes.iter().filter(move |(_, work)| **work == id).map(|(sandbox, _)| sandbox)
    }

    fn check_known(&self, project: &Option<ProjectId>) -> Result<(), Refused> {
        match project {
            Some(id) if !self.db.projects.contains_key(id) => Err(refused!("no project {id}")),
            _ => Ok(()),
        }
    }

    fn check_name_free(&self, name: &ProjectName) -> Result<(), Refused> {
        match self.db.project_named(name) {
            Some(_) => Err(refused!("another project is named {name}")),
            None => Ok(()),
        }
    }

    fn check_creatable(&self, id: WorkId) -> Result<(), Refused> {
        let ticket = self.db.works.ticket(id)?;
        if ticket.project.is_none() {
            return Err(refused!("{id} has no project to make a workspace from"));
        }
        if ticket.status.is_finished() {
            return Err(refused!("{id} is finished; reopen it first"));
        }
        if self.host.workspaces.contains(&id) {
            return Err(refused!("{id} already has a workspace"));
        }
        if self.host.workspaces.len() >= self.limit {
            return Err(refused!("{} Works are already active", self.limit));
        }
        Ok(())
    }

    fn check_active(&self, id: WorkId) -> Result<(), Refused> {
        if self.host.workspaces.contains(&id) { Ok(()) } else { Err(refused!("{id} has no workspace")) }
    }

    fn check_idle(&self, id: WorkId) -> Result<(), Refused> {
        if self.is_idle(id) { Ok(()) } else { Err(refused!("a session is already running in {id}")) }
    }

    fn check_closed(&self, sandbox: &SandboxId) -> Result<(), Refused> {
        if self.host.sandboxes.contains_key(sandbox) { Err(refused!("sandbox {sandbox} is already open")) } else { Ok(()) }
    }

    fn check_new(&self, session: &SessionId) -> Result<(), Refused> {
        if self.db.sessions.contains_key(session) { Err(refused!("session {session} already exists")) } else { Ok(()) }
    }

    // ---- changes ----

    /// Opens the sandbox and runs the session in it, recording the session
    /// if it is new.
    fn run(&mut self, changes: &mut Vec<Change>, session: SessionId, sandbox: SandboxId, id: WorkId) {
        if !self.db.sessions.contains_key(&session) {
            self.record(changes, Change::RecordSession(session.clone(), id));
        }
        if self.db.to_restore.contains(&session) {
            self.record(changes, Change::StopAwaiting(session.clone()));
        }
        self.record(changes, Change::OpenSandbox(sandbox.clone(), id));
        self.record(changes, Change::Run(session, sandbox));
    }

    /// Releases a finished Work that no sandbox and no pending restore holds.
    fn settle(&mut self, changes: &mut Vec<Change>, id: WorkId) {
        let held = self.sandboxes_of(id).next().is_some()
            || self.db.to_restore.iter().any(|session| self.db.sessions[session] == id);
        if self.host.workspaces.contains(&id) && self.db.works.is_finished(id) && !held {
            self.release(changes, id);
        }
    }

    fn release(&mut self, changes: &mut Vec<Change>, id: WorkId) {
        let inside: Vec<SandboxId> = self.sandboxes_of(id).cloned().collect();
        for sandbox in inside {
            self.record(changes, Change::CloseSandbox(sandbox));
        }
        self.record(changes, Change::RemoveWorkspace(id));
    }

    fn record(&mut self, changes: &mut Vec<Change>, change: Change) {
        self.perform(&change);
        changes.push(change);
    }

    fn perform(&mut self, change: &Change) {
        let (db, host) = (&mut self.db, &mut self.host);
        match change.clone() {
            Change::AddProject(id, project) => {
                db.projects.insert(id, project);
            }
            Change::RenameProject(id, name) => {
                if let Some(project) = db.projects.get_mut(&id) {
                    project.name = name;
                }
            }
            Change::CreateWork(id, ticket) | Change::SetTicket(id, ticket) => db.works.insert(id, ticket),
            Change::RecordSession(session, id) => {
                db.sessions.insert(session, id);
            }
            Change::AwaitRestore(session) => {
                db.to_restore.insert(session);
            }
            Change::StopAwaiting(session) => {
                db.to_restore.remove(&session);
            }
            Change::CreateWorkspace(id) => {
                host.workspaces.insert(id);
            }
            Change::RemoveWorkspace(id) => {
                host.workspaces.remove(&id);
            }
            Change::OpenSandbox(sandbox, id) => {
                host.sandboxes.insert(sandbox, id);
            }
            Change::CloseSandbox(sandbox) => {
                host.sandboxes.remove(&sandbox);
                host.running.retain(|_, running_in| *running_in != sandbox);
            }
            Change::Run(session, sandbox) => {
                host.running.insert(session, sandbox);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> ProjectName {
        name.parse().unwrap()
    }

    #[test]
    fn project_names_stay_unique_and_renaming_keeps_the_id() {
        let mut server = Server::new(2);
        let (first, second) = (ProjectId::new(), ProjectId::new());
        let project = |name: &str| Project { name: named(name), url: "url".into() };
        server.add_project(first, project("a")).unwrap();

        assert_eq!(server.add_project(second, project("a")), Err(refused!("another project is named {}", named("a"))));
        server.add_project(second, project("b")).unwrap();
        assert_eq!(server.rename_project(second, named("a")), Err(refused!("another project is named {}", named("a"))));
        server.rename_project(first, named("a")).unwrap();
        server.rename_project(first, named("c")).unwrap();

        assert_eq!(server.db().project_named(&named("c")), Some(first));
        assert_eq!(server.db().project_named(&named("a")), None);
    }
}
