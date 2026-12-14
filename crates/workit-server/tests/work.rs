//! Replays traces of spec/work.qnt's workit steps against the server kept in
//! SQLite: every request the spec takes, the server takes, every one it
//! refuses, it refuses, and what the database holds after every step
//! matches the spec's database and host.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use tempfile::TempDir;
use workit_core::{
    Actor, Decision, Launch, Project, ProjectId, Refused, SandboxId, SessionId, State, Ticket, project, sandbox, session,
    work, workspace,
};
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

/// A spec project's name is its identity, so it maps to an id; the id
/// repeats the name, which is one letter of the id alphabet.
fn project(name: &Id) -> ProjectId {
    name.repeat(6).parse().expect("spec project names are one id letter")
}

fn spec_project_name(project: &ProjectId) -> Id {
    project.to_string()[..1].to_owned()
}

fn place(spec: SpecProject) -> Option<ProjectId> {
    match spec {
        SpecProject::NoProject => None,
        SpecProject::In(name) => Some(project(&name)),
    }
}

fn spec_place(project: &Option<ProjectId>) -> SpecProject {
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

/// The server in a new database.
struct WorkDriver {
    _dir: TempDir,
    store: Store,
}

impl Default for WorkDriver {
    fn default() -> WorkDriver {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let store = Store::open(&dir.path().join("workit.db")).expect("a new database");
        WorkDriver { _dir: dir, store }
    }
}

impl WorkDriver {
    fn state(&self) -> Result<State> {
        Ok(self.store.load(LIMIT)?)
    }

    fn request(&mut self, decide: impl FnOnce(&State) -> std::result::Result<Decision, Refused>) -> Result {
        self.store.request(LIMIT, decide)?.commit()?;
        Ok(())
    }

    fn refused(&mut self, decide: impl FnOnce(&State) -> std::result::Result<Decision, Refused>) -> Result {
        let outcome = self.store.request(LIMIT, decide).map(|pending| pending.decision);
        anyhow::ensure!(
            matches!(outcome, Err(Error::Refused(_))),
            "the spec refuses this request but the server answered {outcome:?}",
        );
        Ok(())
    }

    fn ticket_with(&self, w: &Id, spec: SpecStatus) -> Result<Ticket> {
        let mut ticket = self.state()?.works.ticket(work_id(w))?.clone();
        ticket.status = status(spec);
        Ok(ticket)
    }

    fn ticket_in(&self, w: &Id, spec: SpecProject) -> Result<Ticket> {
        let mut ticket = self.state()?.works.ticket(work_id(w))?.clone();
        ticket.project = place(spec);
        Ok(ticket)
    }
}

impl quint_connect::State<WorkDriver> for SpecState {
    fn from_driver(driver: &WorkDriver) -> Result<SpecState> {
        let state = driver.state()?;
        let tickets = state.works.tickets();
        Ok(SpecState {
            db: Db {
                projects: state.projects.keys().map(spec_project_name).collect(),
                project_of: tickets.iter().map(|(&id, t)| (spec_id(id), spec_place(&t.project))).collect(),
                works: tickets.iter().map(|(&id, t)| (spec_id(id), spec_status(t.status))).collect(),
                sessions: state.sessions.iter().map(|(s, session)| (s.to_string(), spec_id(session.work))).collect(),
                to_restore: names(state.sessions.iter().filter(|(_, s)| s.awaiting_restore).map(|(s, _)| s)),
            },
            host: Host {
                workspaces: state.workspaces.iter().map(|&id| spec_id(id)).collect(),
                sandboxes: state.sandboxes.iter().map(|(x, &id)| (x.to_string(), spec_id(id))).collect(),
                running: state.running.iter().map(|(s, x)| (s.to_string(), x.to_string())).collect(),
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
                let id = project(&name);
                let repo = Project { name: name.parse()?, url: format!("url-{name}").as_str().into() };
                self.request(|state| project::add(state, id, repo))?
            },
            createWork(w, project) => {
                let (id, ticket) = (work_id(&w), new_ticket(project));
                self.request(|state| work::create(state, id, ticket))?
            },
            createWorkRefused(w, project) => {
                let (id, ticket) = (work_id(&w), new_ticket(project));
                self.refused(|state| work::create(state, id, ticket))?
            },
            moveTo(actor, w, project) => {
                let (actor, id, ticket) = (self::actor(actor), work_id(&w), self.ticket_in(&w, project)?);
                self.request(|state| work::apply(state, &actor, id, ticket))?
            },
            moveRefused(actor, w, project) => {
                let (actor, id, ticket) = (self::actor(actor), work_id(&w), self.ticket_in(&w, project)?);
                self.refused(|state| work::apply(state, &actor, id, ticket))?
            },
            apply(actor, w, status) => {
                let (actor, id, ticket) = (self::actor(actor), work_id(&w), self.ticket_with(&w, status)?);
                self.request(|state| work::apply(state, &actor, id, ticket))?
            },
            applyRefused(actor, w, status) => {
                let (actor, id, ticket) = (self::actor(actor), work_id(&w), self.ticket_with(&w, status)?);
                self.refused(|state| work::apply(state, &actor, id, ticket))?
            },
            createWorkspace(w) => {
                let id = work_id(&w);
                self.request(|state| workspace::create(state, id))?
            },
            createWorkspaceRefused(w) => {
                let id = work_id(&w);
                self.refused(|state| workspace::create(state, id))?
            },
            deleteWorkspace(w) => {
                let id = work_id(&w);
                self.request(|state| workspace::delete(state, id))?
            },
            openSandbox(x, w) => {
                let (sandbox, id) = (sandbox(&x), work_id(&w));
                self.request(|state| sandbox::open(state, sandbox, id))?
            },
            closeSandbox(x) => {
                let sandbox = sandbox(&x);
                self.request(|state| sandbox::close(state, &sandbox))?
            },
            stop(s) => {
                let session = session(&s);
                self.request(|state| session::stop(state, &session))?
            },
            launch(w, x, choice) => {
                let (id, sandbox, launch) = (work_id(&w), sandbox(&x), self::launch(choice));
                self.request(|state| session::launch(state, id, sandbox, launch))?
            },
            launchRefused(w, x, choice) => {
                let (id, sandbox, launch) = (work_id(&w), sandbox(&x), self::launch(choice));
                self.refused(|state| session::launch(state, id, sandbox, launch))?
            },
            restore(s, x) => {
                let (pending, sandbox) = (session(&s), sandbox(&x));
                self.request(|state| session::restore(state, &pending, sandbox))?
            },
            hostDies => self.request(|state| Ok(session::host_dies(state)))?,
        })
    }
}

#[quint_run(spec = "../../spec/work.qnt", step = "workitStep", max_samples = 300, max_steps = 20)]
fn server_keeps_works_as_the_spec_says() -> impl Driver {
    WorkDriver::default()
}
