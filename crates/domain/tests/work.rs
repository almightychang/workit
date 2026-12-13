//! Replays traces of spec/work.qnt's workit steps against Server: every
//! request the spec takes, Server takes, every one it refuses, Server
//! refuses, and the database and host match after every step.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use domain::{Actor, Launch, SandboxId, Server, SessionId, Ticket};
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
    works: BTreeMap<Id, SpecStatus>,
    sessions: BTreeMap<Id, Id>,
    to_restore: BTreeSet<Id>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Host {
    workspaces: BTreeSet<Id>,
    deleting: BTreeSet<Id>,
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

#[derive(Debug, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecLaunch {
    Start(Id),
    Resume(Id),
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

fn refused(result: std::result::Result<(), domain::Refused>) -> Result {
    anyhow::ensure!(result.is_err(), "the spec refuses this request but Server took it");
    Ok(())
}

fn names<'a, T: ToString + 'a>(ids: impl IntoIterator<Item = &'a T>) -> BTreeSet<Id> {
    ids.into_iter().map(ToString::to_string).collect()
}

/// The server, and the agent's transcripts, which workit does not own.
struct WorkDriver {
    server: Server,
    transcripts: BTreeSet<SessionId>,
}

impl Default for WorkDriver {
    fn default() -> WorkDriver {
        WorkDriver { server: Server::new(LIMIT), transcripts: BTreeSet::new() }
    }
}

impl WorkDriver {
    fn ticket_with(&self, w: &Id, spec: SpecStatus) -> Result<Ticket> {
        let mut ticket = self.server.db().works.ticket(work_id(w))?.clone();
        ticket.status = status(spec);
        Ok(ticket)
    }

    fn launch(&mut self, w: &Id, x: &Id, choice: SpecLaunch) -> Result {
        let launch = self::launch(choice);
        self.server.launch(work_id(w), sandbox(x), launch.clone())?;
        if let Launch::Start(session) = launch {
            self.transcripts.insert(session);
        }
        Ok(())
    }

    /// Resumes when the agent still has the transcript, else starts afresh.
    fn restore(&mut self, s: &Id, x: &Id, fresh: &Id) -> Result {
        let pending = session(s);
        let fresh = (!self.transcripts.contains(&pending)).then(|| session(fresh));
        self.server.restore(&pending, sandbox(x), fresh.clone())?;
        if let Some(fresh) = fresh.filter(|fresh| self.server.host().running.contains_key(fresh)) {
            self.transcripts.insert(fresh);
        }
        Ok(())
    }
}

impl State<WorkDriver> for SpecState {
    fn from_driver(driver: &WorkDriver) -> Result<SpecState> {
        let (db, host) = (driver.server.db(), driver.server.host());
        Ok(SpecState {
            db: Db {
                works: db.works.tickets().iter().map(|(&id, t)| (spec_id(id), spec_status(t.status))).collect(),
                sessions: db.sessions.iter().map(|(s, &id)| (s.to_string(), spec_id(id))).collect(),
                to_restore: names(&db.to_restore),
            },
            host: Host {
                workspaces: host.workspaces.iter().map(|&id| spec_id(id)).collect(),
                deleting: host.deleting.iter().map(|&id| spec_id(id)).collect(),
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
            createWork(w) => {
                let ticket = Ticket::new(None, "title".into(), jiff::civil::date(2026, 12, 13));
                self.server.create_work(work_id(&w), ticket)?
            },
            apply(actor, w, status) => {
                let ticket = self.ticket_with(&w, status)?;
                self.server.apply(&self::actor(actor), work_id(&w), ticket)?
            },
            applyRefused(actor, w, status) => {
                let ticket = self.ticket_with(&w, status)?;
                refused(self.server.apply(&self::actor(actor), work_id(&w), ticket))?
            },
            createWorkspace(w) => self.server.create_workspace(work_id(&w))?,
            createWorkspaceRefused(w) => refused(self.server.create_workspace(work_id(&w)))?,
            deleteWorkspace(w) => self.server.delete_workspace(work_id(&w))?,
            finishDeleting(w) => self.server.finish_deleting(work_id(&w))?,
            openSandbox(x, w) => self.server.open_sandbox(sandbox(&x), work_id(&w))?,
            closeSandbox(x) => self.server.close_sandbox(&sandbox(&x))?,
            stop(s) => self.server.stop(&session(&s))?,
            launch(w, x, choice) => self.launch(&w, &x, choice)?,
            launchRefused(w, x, choice) => {
                refused(self.server.launch(work_id(&w), sandbox(&x), self::launch(choice)))?
            },
            restore(s, x, fresh) => self.restore(&s, &x, &fresh)?,
            hostDies => self.server.host_dies(),
            transcriptExpires(s) => { self.transcripts.remove(&session(&s)); },
        })
    }
}

#[quint_run(spec = "../../spec/work.qnt", step = "workitStep", max_samples = 300, max_steps = 20)]
fn server_runs_works_as_the_spec_says() -> impl Driver {
    WorkDriver::default()
}
