//! Replays traces of spec/work.qnt's workit steps against the server kept in
//! SQLite: every request the spec takes, the server takes, every one it
//! refuses, it refuses, and what the database holds after every step
//! matches the spec's database and host.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use tempfile::TempDir;
use jiff::civil::date;
use workit_core::{Actor, Agent, Project, ProjectId, SandboxId, SessionId, State, Work};
use workit_server::{Action, Error};
use workit_server::store::{Store, Text};
use quint_connect::*;
use serde::Deserialize;
use spec::{Id, SpecStatus, spec_id, spec_status, status, work_id};


/// The spec leaves a Work's text out; every version the driver writes
/// carries this one.
fn text() -> Text {
    Text { title: "title".into(), created: date(2026, 12, 1), body: String::new() }
}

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
    sessions: BTreeMap<SpecAgent, Id>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Host {
    workspaces: BTreeSet<Id>,
    running: BTreeMap<SpecAgent, Id>,
    shells: BTreeMap<Id, Id>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecAgent {
    AgentOf(Id),
    Desk,
}

fn agent(spec: SpecAgent) -> Agent {
    match spec {
        SpecAgent::AgentOf(w) => Agent::Work(work_id(&w)),
        SpecAgent::Desk => Agent::Desk,
    }
}

fn spec_agent(agent: &Agent) -> SpecAgent {
    match agent {
        Agent::Work(id) => SpecAgent::AgentOf(spec_id(id)),
        Agent::Desk => SpecAgent::Desk,
    }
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

/// A spec project's name is its identity, so it maps to an id; the id
/// repeats the name, which is one letter of the id alphabet.
fn project(name: &Id) -> ProjectId {
    name.repeat(6).as_str().into()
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

fn new_work(spec: SpecProject) -> Work {
    Work { project: place(spec), ..Work::default() }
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
        Ok(self.store.load()?)
    }

    fn request(&mut self, action: Action) -> Result {
        self.store.request(action)?.commit()?;
        Ok(())
    }

    fn refused(&mut self, action: Action) -> Result {
        let outcome = self.store.request(action).map(|_| ());
        anyhow::ensure!(
            matches!(outcome, Err(Error::Refused(_))),
            "the spec refuses this request but the server answered {outcome:?}",
        );
        Ok(())
    }

    fn work_with(&self, w: &Id, spec: SpecStatus) -> Result<Work> {
        let mut work = self.state()?.work(&work_id(w))?.clone();
        work.status = status(spec);
        Ok(work)
    }

    fn work_in(&self, w: &Id, spec: SpecProject) -> Result<Work> {
        let mut work = self.state()?.work(&work_id(w))?.clone();
        work.project = place(spec);
        Ok(work)
    }
}

impl quint_connect::State<WorkDriver> for SpecState {
    fn from_driver(driver: &WorkDriver) -> Result<SpecState> {
        let state = driver.state()?;
        Ok(SpecState {
            db: Db {
                projects: state.projects.keys().map(spec_project_name).collect(),
                project_of: state.works.iter().map(|(id, w)| (spec_id(id), spec_place(&w.project))).collect(),
                works: state.works.iter().map(|(id, w)| (spec_id(id), spec_status(w.status))).collect(),
                sessions: state.sessions.iter().map(|(a, s)| (spec_agent(a), s.to_string())).collect(),
            },
            host: Host {
                workspaces: state.workspaces.iter().map(spec_id).collect(),
                running: state.running.iter().map(|(a, x)| (spec_agent(a), x.to_string())).collect(),
                shells: state.shells.iter().map(|(x, id)| (x.to_string(), spec_id(id))).collect(),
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
                self.request(Action::AddProject { id, project: repo })?
            },
            createWork(w, project) => {
                let (id, work) = (work_id(&w), new_work(project));
                self.request(Action::CreateWork { id, work, text: text() })?
            },
            createWorkRefused(w, project) => {
                let (id, work) = (work_id(&w), new_work(project));
                self.refused(Action::CreateWork { id, work, text: text() })?
            },
            moveTo(actor, w, project) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_in(&w, project)?);
                self.request(Action::Apply { actor, id, work, text: text() })?
            },
            moveRefused(actor, w, project) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_in(&w, project)?);
                self.refused(Action::Apply { actor, id, work, text: text() })?
            },
            apply(actor, w, status) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_with(&w, status)?);
                self.request(Action::Apply { actor, id, work, text: text() })?
            },
            applyRefused(actor, w, status) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_with(&w, status)?);
                self.refused(Action::Apply { actor, id, work, text: text() })?
            },
            release(w) => {
                let id = work_id(&w);
                self.request(Action::Release(id))?
            },
            releaseRefused(w) => {
                let id = work_id(&w);
                self.refused(Action::Release(id))?
            },
            openShell(x, w) => {
                let (sandbox, id) = (sandbox(&x), work_id(&w));
                self.request(Action::OpenShell { sandbox, work: id })?
            },
            openShellRefused(x, w) => {
                let (sandbox, id) = (sandbox(&x), work_id(&w));
                self.refused(Action::OpenShell { sandbox, work: id })?
            },
            launch(a, x, s) => {
                let (agent, sandbox, fresh) = (agent(a), sandbox(&x), session(&s));
                self.request(Action::Launch { agent, sandbox, fresh })?
            },
            launchRefused(a, x, s) => {
                let (agent, sandbox, fresh) = (agent(a), sandbox(&x), session(&s));
                self.refused(Action::Launch { agent, sandbox, fresh })?
            },
            stop(a) => {
                let agent = agent(a);
                self.request(Action::Stop(agent))?
            },
            stopRefused(a) => {
                let agent = agent(a);
                self.refused(Action::Stop(agent))?
            },
            closeSandbox(x) => {
                let sandbox = sandbox(&x);
                self.request(Action::Close(sandbox))?
            },
            restart => {
                let sandboxes = self.state()?.running;
                self.request(Action::Restart { sandboxes })?
            },
        })
    }
}

#[quint_run(spec = "../../spec/work.qnt", max_samples = 300, max_steps = 20)]
fn server_keeps_works_as_the_spec_says() -> impl Driver {
    WorkDriver::default()
}
