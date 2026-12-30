//! Replays traces of spec/work.qnt's workit steps against the server kept in
//! SQLite: every request the spec takes, the server takes, every one it
//! refuses, it refuses, and what the database holds after every step
//! matches the spec's database and host.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use tempfile::TempDir;
use jiff::civil::date;
use workit_core::{Account, Actor, Agent, AgentId, Project, ProjectId, SandboxId, SessionId, State, Work, Workspace};
use workit_server::{Action, Error, Fresh};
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
    project_of: BTreeMap<Id, Id>,
    agents: BTreeMap<Id, SpecAgent>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct SpecAgent {
    workspace: SpecWorkspace,
    account: Id,
    session: Id,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum Wish {
    Any,
    On(Id),
}

fn account(wish: Wish) -> Option<Account> {
    match wish {
        Wish::Any => None,
        Wish::On(account) => Some(account.parse().expect("the spec's accounts are accounts")),
    }
}

#[derive(Debug, PartialEq, Deserialize)]
struct Host {
    workspaces: BTreeSet<Id>,
    running: BTreeMap<Id, Id>,
    shells: BTreeMap<Id, Id>,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecWorkspace {
    OfWork(Id),
    Desk,
}

fn workspace(spec: SpecWorkspace) -> Workspace {
    match spec {
        SpecWorkspace::OfWork(w) => Workspace::Work(work_id(&w)),
        SpecWorkspace::Desk => Workspace::Desk,
    }
}

fn spec_agent(agent: &Agent) -> SpecAgent {
    SpecAgent {
        workspace: agent.workspace.work().map_or(SpecWorkspace::Desk, |id| SpecWorkspace::OfWork(spec_id(id))),
        account: agent.account.to_string(),
        session: agent.session.to_string(),
    }
}

fn agent(g: &Id) -> AgentId {
    g.as_str().into()
}

/// A launch as the spec asks for it: `g` and `s` name the agent it begins.
fn launch(g: Id, v: SpecWorkspace, x: Id, s: Id, wish: Wish) -> Action {
    let fresh = Fresh { id: agent(&g), session: session(&s), account: "claude".parse().expect("the spec's default account") };
    Action::Launch { workspace: workspace(v), account: account(wish), fresh, sandbox: sandbox(&x) }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecActor {
    Outside,
    Inside(Id),
}

/// A spec project's name is its identity, so it maps to an id; the id
/// repeats the name, which is one letter of the id alphabet.
fn project(name: &Id) -> ProjectId {
    name.repeat(6).as_str().into()
}

fn spec_project_name(project: &ProjectId) -> Id {
    project.to_string()[..1].to_owned()
}

fn new_work(name: Id) -> Work {
    Work::new(project(&name))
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

    fn work_in(&self, w: &Id, name: Id) -> Result<Work> {
        let mut work = self.state()?.work(&work_id(w))?.clone();
        work.project = project(&name);
        Ok(work)
    }
}

impl quint_connect::State<WorkDriver> for SpecState {
    fn from_driver(driver: &WorkDriver) -> Result<SpecState> {
        let state = driver.state()?;
        Ok(SpecState {
            db: Db {
                projects: state.projects.keys().map(spec_project_name).collect(),
                project_of: state.works.iter().map(|(id, w)| (spec_id(id), spec_project_name(&w.project))).collect(),
                works: state.works.iter().map(|(id, w)| (spec_id(id), spec_status(w.status))).collect(),
                agents: state.agents.iter().map(|(g, agent)| (g.to_string(), spec_agent(agent))).collect(),
            },
            host: Host {
                workspaces: state.workspaces.iter().map(spec_id).collect(),
                running: state.running().map(|(g, x)| (g.to_string(), x.to_string())).collect(),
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
            createWork(w, name) => {
                let (id, work) = (work_id(&w), new_work(name));
                self.request(Action::CreateWork { id, work, text: text() })?
            },
            createWorkRefused(w, name) => {
                let (id, work) = (work_id(&w), new_work(name));
                self.refused(Action::CreateWork { id, work, text: text() })?
            },
            moveTo(actor, w, name) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_in(&w, name)?);
                self.request(Action::Apply { actor, id, work, text: text() })?
            },
            moveRefused(actor, w, name) => {
                let (actor, id, work) = (self::actor(actor), work_id(&w), self.work_in(&w, name)?);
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
            launch(g, v, x, s, wish) => self.request(self::launch(g, v, x, s, wish))?,
            launchRefused(g, v, x, s, wish) => self.refused(self::launch(g, v, x, s, wish))?,
            stop(g) => self.request(Action::Stop(agent(&g)))?,
            stopRefused(g) => self.refused(Action::Stop(agent(&g)))?,
            closeSandbox(x) => {
                let sandbox = sandbox(&x);
                self.request(Action::SandboxExited(sandbox))?
            },
            restart => {
                let sandboxes = self.state()?.running().map(|(g, x)| (g.clone(), x.clone())).collect();
                self.request(Action::ServerRestarted { sandboxes })?
            },
        })
    }
}

#[quint_run(spec = "../../spec/work.qnt", max_samples = 300, max_steps = 20)]
fn server_keeps_works_as_the_spec_says() -> impl Driver {
    WorkDriver::default()
}
