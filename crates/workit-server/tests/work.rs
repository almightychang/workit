//! Replays traces of spec/work.qnt's workit steps against the server kept in
//! SQLite: every request the spec takes, the server takes, every one it
//! refuses, it refuses, and what the database holds after every step
//! matches the spec's database and host.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use tempfile::TempDir;
use workit_server::domain::{Actor, Change, Launch, Project, Refused, SandboxId, Server, SessionId, Ticket};
use workit_server::Error;
use workit_server::store::Store;
use quint_connect::*;
use serde::Deserialize;
use spec::{Id, SpecStatus, spec_id, spec_status, status, work_id};

const LIMIT: usize = 2;

#[derive(Debug, PartialEq, Deserialize)]
struct SpecState {
    db: Db,
    host: Host,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Db {
    projects: BTreeSet<Id>,
    works: BTreeMap<Id, SpecStatus>,
    project_of: BTreeMap<Id, SpecProject>,
    sessions: BTreeMap<Id, Id>,
    to_restore: BTreeSet<Id>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Host {
    workspaces: BTreeSet<Id>,
    sandboxes: BTreeMap<Id, Id>,
    running: BTreeMap<Id, Id>,
    transcripts: BTreeSet<Id>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecActor {
    Outside,
    Inside(Id),
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecProject {
    NoProject,
    In(Id),
}

#[derive(Debug, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecLaunch {
    Start(Id),
    Resume(Id),
}

fn project(name: &Id) -> Project {
    format!("owner/{name}").parse().expect("spec project names are repository names")
}

fn spec_project_name(project: &Project) -> Id {
    project.to_string().trim_start_matches("owner/").to_owned()
}

fn place(spec: SpecProject) -> Option<Project> {
    match spec {
        SpecProject::NoProject => None,
        SpecProject::In(name) => Some(project(&name)),
    }
}

fn spec_place(project: &Option<Project>) -> SpecProject {
    project.as_ref().map_or(SpecProject::NoProject, |project| SpecProject::In(spec_project_name(project)))
}

fn new_ticket(spec: SpecProject) -> Ticket {
    Ticket::new(place(spec), "title".into(), jiff::civil::date(2026, 12, 13))
}

fn sandbox(x: &Id) -> SandboxId {
    x.as_str().into()
}

fn session(s: &Id) -> SessionId {
    s.as_str().into()
}

fn actor(spec: SpecActor) -> Actor {
    match spec {
        SpecActor::Outside => Actor::Outside,
        SpecActor::Inside(x) => Actor::Inside(sandbox(&x)),
    }
}

fn launch(spec: SpecLaunch) -> Launch {
    match spec {
        SpecLaunch::Start(s) => Launch::Start(session(&s)),
        SpecLaunch::Resume(s) => Launch::Resume(session(&s)),
    }
}

fn names<'a, T: ToString + 'a>(ids: impl IntoIterator<Item = &'a T>) -> BTreeSet<Id> {
    ids.into_iter().map(ToString::to_string).collect()
}

/// The server in a fresh database, and the agent's transcripts, which
/// workit does not own.
struct WorkDriver {
    _dir: TempDir,
    store: Store,
    transcripts: BTreeSet<SessionId>,
}

impl Default for WorkDriver {
    fn default() -> WorkDriver {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let store = Store::open(&dir.path().join("workit.db")).expect("a new database");
        WorkDriver { _dir: dir, store, transcripts: BTreeSet::new() }
    }
}

impl WorkDriver {
    fn server(&self) -> Result<Server> {
        Ok(self.store.load(LIMIT)?)
    }

    fn request(&mut self, handle: impl FnOnce(&mut Server) -> std::result::Result<Vec<Change>, Refused>) -> Result {
        self.store.request(LIMIT, handle)?.commit()?;
        Ok(())
    }

    fn refused(&mut self, handle: impl FnOnce(&mut Server) -> std::result::Result<Vec<Change>, Refused>) -> Result {
        let outcome = self.store.request(LIMIT, handle).map(|pending| pending.changes);
        anyhow::ensure!(
            matches!(outcome, Err(Error::Refused(_))),
            "the spec refuses this request but the server answered {outcome:?}",
        );
        Ok(())
    }

    fn ticket_with(&self, w: &Id, spec: SpecStatus) -> Result<Ticket> {
        let mut ticket = self.server()?.db().works.ticket(work_id(w))?.clone();
        ticket.status = status(spec);
        Ok(ticket)
    }

    fn ticket_in(&self, w: &Id, spec: SpecProject) -> Result<Ticket> {
        let mut ticket = self.server()?.db().works.ticket(work_id(w))?.clone();
        ticket.project = place(spec);
        Ok(ticket)
    }

    fn launch(&mut self, w: &Id, x: &Id, choice: SpecLaunch) -> Result {
        let launch = self::launch(choice);
        let (id, sandbox) = (work_id(w), sandbox(x));
        self.request(|server| server.launch(id, sandbox, launch.clone()))?;
        if let Launch::Start(session) = launch {
            self.transcripts.insert(session);
        }
        Ok(())
    }

    /// Resumes when the agent still has the transcript, else starts afresh.
    fn restore(&mut self, s: &Id, x: &Id, fresh: &Id) -> Result {
        let (pending, sandbox) = (session(s), sandbox(x));
        let fresh = (!self.transcripts.contains(&pending)).then(|| session(fresh));
        let started = fresh.clone();
        self.request(|server| server.restore(&pending, sandbox, fresh))?;
        if let Some(fresh) = started.filter(|fresh| self.running(fresh)) {
            self.transcripts.insert(fresh);
        }
        Ok(())
    }

    fn running(&self, session: &SessionId) -> bool {
        self.server().is_ok_and(|server| server.host().running.contains_key(session))
    }
}

impl State<WorkDriver> for SpecState {
    fn from_driver(driver: &WorkDriver) -> Result<SpecState> {
        let server = driver.server()?;
        let (db, host) = (server.db(), server.host());
        Ok(SpecState {
            db: Db {
                projects: db.projects.keys().map(spec_project_name).collect(),
                project_of: db.works.tickets().iter().map(|(&id, t)| (spec_id(id), spec_place(&t.project))).collect(),
                works: db.works.tickets().iter().map(|(&id, t)| (spec_id(id), spec_status(t.status))).collect(),
                sessions: db.sessions.iter().map(|(s, &id)| (s.to_string(), spec_id(id))).collect(),
                to_restore: names(&db.to_restore),
            },
            host: Host {
                workspaces: host.workspaces.iter().map(|&id| spec_id(id)).collect(),
                sandboxes: host.sandboxes.iter().map(|(x, &id)| (x.to_string(), spec_id(id))).collect(),
                running: host.running.iter().map(|(s, x)| (s.to_string(), x.to_string())).collect(),
                transcripts: names(&driver.transcripts),
            },
        })
    }
}

impl Driver for WorkDriver {
    type State = SpecState;

    fn step(&mut self, step: &Step) -> Result {
        switch!(step {
            init => *self = WorkDriver::default(),
            addProject(name) => {
                let project = project(&name);
                self.request(|server| server.add_project(project, format!("url-{name}").as_str().into()))?
            },
            createWork(w, project) => {
                let (id, ticket) = (work_id(&w), new_ticket(project));
                self.request(|server| server.create_work(id, ticket))?
            },
            createWorkRefused(w, project) => {
                let (id, ticket) = (work_id(&w), new_ticket(project));
                self.refused(|server| server.create_work(id, ticket))?
            },
            moveTo(actor, w, project) => {
                let (actor, id, ticket) = (self::actor(actor), work_id(&w), self.ticket_in(&w, project)?);
                self.request(|server| server.apply(&actor, id, ticket))?
            },
            moveRefused(actor, w, project) => {
                let (actor, id, ticket) = (self::actor(actor), work_id(&w), self.ticket_in(&w, project)?);
                self.refused(|server| server.apply(&actor, id, ticket))?
            },
            apply(actor, w, status) => {
                let (actor, id, ticket) = (self::actor(actor), work_id(&w), self.ticket_with(&w, status)?);
                self.request(|server| server.apply(&actor, id, ticket))?
            },
            applyRefused(actor, w, status) => {
                let (actor, id, ticket) = (self::actor(actor), work_id(&w), self.ticket_with(&w, status)?);
                self.refused(|server| server.apply(&actor, id, ticket))?
            },
            createWorkspace(w) => {
                let id = work_id(&w);
                self.request(|server| server.create_workspace(id))?
            },
            createWorkspaceRefused(w) => {
                let id = work_id(&w);
                self.refused(|server| server.create_workspace(id))?
            },
            deleteWorkspace(w) => {
                let id = work_id(&w);
                self.request(|server| server.delete_workspace(id))?
            },
            openSandbox(x, w) => {
                let (sandbox, id) = (sandbox(&x), work_id(&w));
                self.request(|server| server.open_sandbox(sandbox, id))?
            },
            closeSandbox(x) => {
                let sandbox = sandbox(&x);
                self.request(|server| server.close_sandbox(&sandbox))?
            },
            stop(s) => {
                let session = session(&s);
                self.request(|server| server.stop(&session))?
            },
            launch(w, x, choice) => self.launch(&w, &x, choice)?,
            launchRefused(w, x, choice) => {
                let (id, sandbox, launch) = (work_id(&w), sandbox(&x), self::launch(choice));
                self.refused(|server| server.launch(id, sandbox, launch))?
            },
            restore(s, x, fresh) => self.restore(&s, &x, &fresh)?,
            hostDies => self.request(|server| Ok(server.host_dies()))?,
            transcriptExpires(s) => { self.transcripts.remove(&session(&s)); },
        })
    }
}

#[quint_run(spec = "../../spec/work.qnt", step = "workitStep", max_samples = 300, max_steps = 20)]
fn server_keeps_works_as_the_spec_says() -> impl Driver {
    WorkDriver::default()
}
