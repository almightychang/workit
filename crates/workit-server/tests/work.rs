//! Replays traces of spec/work.qnt's workit steps against the server kept in
//! SQLite: every request the spec takes, the server takes, every one it
//! refuses, it refuses, and what the database holds after every step
//! matches the spec's.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use tempfile::TempDir;
use jiff::civil::date;
use workit_core::{AccountName, Actor, Fresh, Program, Project, ProjectId, Sandbox, SandboxId, SessionId, State, Work, Workspace};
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
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Db {
    projects: BTreeSet<Id>,
    works: BTreeMap<Id, SpecStatus>,
    project_of: BTreeMap<Id, Id>,
    open: BTreeSet<Id>,
    sandboxes: BTreeMap<Id, SpecSandbox>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct SpecSandbox {
    workspace: Id,
    program: SpecProgram,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecProgram {
    AgentOf(SpecAgent),
    Shell,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpecAgent {
    account: Id,
    session: Id,
    is_running: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum Wish {
    Any,
    On(Id),
}

fn account(wish: Wish) -> Option<AccountName> {
    match wish {
        Wish::Any => None,
        Wish::On(account) => Some(account.parse().expect("the spec's accounts are accounts")),
    }
}

/// The spec calls a Work's workspace as the Work is.
fn spec_workspace(state: &State, workspace: &Workspace) -> Id {
    state.work_in(workspace).map_or_else(|| workspace.to_string(), spec_id)
}

fn spec_sandbox(state: &State, sandbox: &Sandbox) -> SpecSandbox {
    let program = match &sandbox.program {
        Program::Agent(agent) => SpecProgram::AgentOf(SpecAgent {
            account: agent.account.to_string(),
            session: agent.session.to_string(),
            is_running: agent.is_running,
        }),
        Program::Shell => SpecProgram::Shell,
    };
    SpecSandbox { workspace: spec_workspace(state, &sandbox.workspace), program }
}

/// What an agent begins with, as the spec names it.
fn fresh(x: &Id, s: &Id) -> Fresh {
    Fresh { sandbox: sandbox(x), session: session(s), account: "claude".parse().expect("the spec's default account") }
}

fn launch(w: Id, x: Id, s: Id, wish: Wish) -> Action {
    Action::Launch { work: work_id(&w), account: account(wish), fresh: fresh(&x, &s) }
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
                open: state.open.iter().map(|workspace| spec_workspace(&state, workspace)).collect(),
                sandboxes: state.sandboxes.iter().map(|(x, sandbox)| (x.to_string(), spec_sandbox(&state, sandbox))).collect(),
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
            launch(w, x, s, wish) => self.request(self::launch(w, x, s, wish))?,
            launchRefused(w, x, s, wish) => self.refused(self::launch(w, x, s, wish))?,
            launchDesk(x, s) => self.request(Action::LaunchDesk(fresh(&x, &s)))?,
            launchDeskRefused(x, s) => self.refused(Action::LaunchDesk(fresh(&x, &s)))?,
            stop(w) => self.request(Action::Stop(work_id(&w)))?,
            stopRefused(w) => self.refused(Action::Stop(work_id(&w)))?,
            exit(x) => self.request(Action::SandboxExited(sandbox(&x)))?,
            restart(lost) => {
                let lost: BTreeSet<Id> = lost;
                self.request(Action::ServerRestarted { lost: lost.iter().map(sandbox).collect() })?
            },
        })
    }
}

#[quint_run(spec = "../../spec/work.qnt", max_samples = 300, max_steps = 20)]
fn server_keeps_works_as_the_spec_says() -> impl Driver {
    WorkDriver::default()
}
