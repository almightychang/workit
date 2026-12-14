//! Replays traces of spec/work.qnt's workit steps against the server kept in
//! SQLite: every request the spec takes, the server takes, every one it
//! refuses, it refuses, and what the database holds after every step
//! matches the spec's database and host.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use tempfile::TempDir;
use workit_core::{Actor, Project, ProjectId, Refused, SandboxId, SessionId, State, Work, desk, project, work, workspace};
use workit_server::Error;
use workit_server::store::Store;
use quint_connect::*;
use serde::Deserialize;
use spec::{Id, SpecStatus, spec_id, spec_status, status, work_id};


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
    desk: BTreeSet<Id>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Host {
    workspaces: BTreeSet<Id>,
    sandboxes: BTreeMap<Id, Id>,
    running: BTreeMap<Id, Id>,
    desk: BTreeSet<Id>,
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

    fn request(&mut self, decide: impl FnOnce(&mut State) -> std::result::Result<(), Refused>) -> Result {
        self.store.request(None, decide)?.commit()?;
        Ok(())
    }

    fn refused(&mut self, decide: impl FnOnce(&mut State) -> std::result::Result<(), Refused>) -> Result {
        let outcome = self.store.request(None, decide).map(|_| ());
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
                sessions: state.sessions.iter().map(|(id, s)| (spec_id(id), s.to_string())).collect(),
                desk: state.desk.session.iter().map(ToString::to_string).collect(),
            },
            host: Host {
                workspaces: state.workspaces.iter().map(spec_id).collect(),
                sandboxes: state.sandboxes.iter().map(|(x, id)| (x.to_string(), spec_id(id))).collect(),
                running: state.running.iter().map(|(id, x)| (spec_id(id), x.to_string())).collect(),
                desk: state.desk.sandbox.iter().map(ToString::to_string).collect(),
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
                let (id, work) = (work_id(&w), new_work(project));
                self.request(|state| work::create(state, id, work))?
            },
            createWorkRefused(w, project) => {
                let (id, work) = (work_id(&w), new_work(project));
                self.refused(|state| work::create(state, id, work))?
            },
            moveTo(actor, w, project) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_in(&w, project)?);
                self.request(|state| work::apply(state, &actor, id, work))?
            },
            moveRefused(actor, w, project) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_in(&w, project)?);
                self.refused(|state| work::apply(state, &actor, id, work))?
            },
            apply(actor, w, status) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_with(&w, status)?);
                self.request(|state| work::apply(state, &actor, id, work))?
            },
            applyRefused(actor, w, status) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_with(&w, status)?);
                self.refused(|state| work::apply(state, &actor, id, work))?
            },
            openSandbox(x, w) => {
                let (sandbox, id) = (sandbox(&x), work_id(&w));
                self.request(|state| workspace::open(state, sandbox, id))?
            },
            release(w) => {
                let id = work_id(&w);
                self.request(|state| workspace::release(state, id))?
            },
            releaseRefused(w) => {
                let id = work_id(&w);
                self.refused(|state| workspace::release(state, id))?
            },
            openSandboxRefused(x, w) => {
                let (sandbox, id) = (sandbox(&x), work_id(&w));
                self.refused(|state| workspace::open(state, sandbox, id))?
            },
            closeSandbox(x) => {
                let sandbox = sandbox(&x);
                self.request(|state| workspace::close(state, sandbox))?
            },
            stop(w) => {
                let id = work_id(&w);
                self.request(|state| workspace::stop(state, id))?
            },
            launch(w, x, s) => {
                let (id, sandbox, fresh) = (work_id(&w), sandbox(&x), session(&s));
                self.request(|state| workspace::launch(state, id, sandbox, fresh))?
            },
            launchRefused(w, x, s) => {
                let (id, sandbox, fresh) = (work_id(&w), sandbox(&x), session(&s));
                self.refused(|state| workspace::launch(state, id, sandbox, fresh))?
            },
            launchDesk(x, s) => {
                let (sandbox, fresh) = (sandbox(&x), session(&s));
                self.request(|state| desk::launch(state, sandbox, fresh))?
            },
            launchDeskRefused(x, s) => {
                let (sandbox, fresh) = (sandbox(&x), session(&s));
                self.refused(|state| desk::launch(state, sandbox, fresh))?
            },
            stopDesk => self.request(desk::stop)?,
            restart => {
                let state = self.state()?;
                let mut sandboxes = state.running.into_values().chain(state.desk.sandbox);
                self.request(|state| workspace::restart(state, || sandboxes.next().expect("one per running agent")))?
            },
        })
    }
}

#[quint_run(spec = "../../spec/work.qnt", max_samples = 300, max_steps = 20)]
fn server_keeps_works_as_the_spec_says() -> impl Driver {
    WorkDriver::default()
}
