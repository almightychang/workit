//! Replays traces of spec/backlog.qnt against the real Store and TaskGraph:
//! after every step, the files on disk and what `workit list` would show
//! must equal the spec's `files` and `observed`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use domain::{Backlog, Relation, RelationKind, Status, Task, TaskGraph, TaskId, Violation};
use quint_connect::*;
use serde::Deserialize;
use store::Store;
use tempfile::TempDir;

type Id = String;

#[derive(Debug, PartialEq, Deserialize)]
struct SpecState {
    files: BTreeMap<Id, File>,
    observed: Observation,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum File {
    Readable(SpecTask),
    Unreadable,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpecTask {
    status: SpecStatus,
    blocked_by: BTreeSet<Id>,
    derived_from: BTreeSet<Id>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(tag = "tag")]
enum SpecStatus {
    Backlog,
    ToDo,
    InProgress,
    InReview,
    Done,
    Closed,
}

const STATUSES: [(SpecStatus, Status); 6] = [
    (SpecStatus::Backlog, Status::Backlog),
    (SpecStatus::ToDo, Status::ToDo),
    (SpecStatus::InProgress, Status::InProgress),
    (SpecStatus::InReview, Status::InReview),
    (SpecStatus::Done, Status::Done),
    (SpecStatus::Closed, Status::Closed),
];

#[derive(Debug, PartialEq, Deserialize)]
struct Observation {
    broken: BTreeSet<Id>,
    violations: BTreeSet<SpecViolation>,
    startable: BTreeSet<Id>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(tag = "tag", content = "value")]
enum SpecViolation {
    UnresolvedTarget { kind: Kind, from: Id, target: Id },
    Cycle { kind: Kind, through: Id },
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(tag = "tag")]
enum Kind {
    BlockedBy,
    DerivedFrom,
}

fn task_id(id: &str) -> TaskId {
    id.repeat(6).parse().expect("spec ids are single task-id characters")
}

fn spec_id(id: TaskId) -> Id {
    id.to_string()[..1].to_owned()
}

fn status(spec: SpecStatus) -> Status {
    STATUSES.iter().find(|(s, _)| *s == spec).expect("every spec status has a twin").1
}

fn spec_status(status: Status) -> SpecStatus {
    STATUSES.iter().find(|(_, s)| *s == status).expect("every status has a twin").0
}

fn spec_task(task: &Task) -> SpecTask {
    let targets = |kind| task.relations.iter().filter(|r| r.kind() == kind).map(|r| spec_id(r.target())).collect();
    SpecTask {
        status: spec_status(task.status),
        blocked_by: targets(RelationKind::BlockedBy),
        derived_from: targets(RelationKind::DerivedFrom),
    }
}

fn spec_kind(kind: RelationKind) -> Kind {
    match kind {
        RelationKind::BlockedBy => Kind::BlockedBy,
        RelationKind::DerivedFrom => Kind::DerivedFrom,
    }
}

fn spec_violation(violation: &Violation) -> SpecViolation {
    match *violation {
        Violation::UnresolvedTarget { kind, from, target } => SpecViolation::UnresolvedTarget {
            kind: spec_kind(kind),
            from: spec_id(from),
            target: spec_id(target),
        },
        Violation::Cycle { kind, through } => {
            SpecViolation::Cycle { kind: spec_kind(kind), through: spec_id(through) }
        }
    }
}

struct BacklogDriver {
    _dir: TempDir,
    store: Store,
}

impl Default for BacklogDriver {
    fn default() -> BacklogDriver {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let store = Store::locate(dir.path());
        BacklogDriver { _dir: dir, store }
    }
}

impl BacklogDriver {
    fn workit_new(&self, i: Id) -> Result {
        let task = Task::new(task_id(&i), None, i, jiff::civil::date(2026, 12, 12));
        self.store.create(&task)?;
        Ok(())
    }

    fn agent_write(
        &self,
        i: Id,
        status: SpecStatus,
        blockers: BTreeSet<Id>,
        origins: BTreeSet<Id>,
        unreadable: bool,
    ) -> Result {
        let path = self.store.task_file(task_id(&i));
        fs::create_dir_all(path.parent().expect("a task file sits in its task folder"))?;
        let text = if unreadable {
            "an agent's half-written note\n".to_owned()
        } else {
            let relations = blockers
                .iter()
                .map(|b| Relation::BlockedBy(task_id(b)))
                .chain(origins.iter().map(|o| Relation::DerivedFrom(task_id(o))));
            task_md(&i, status, relations)
        };
        fs::write(path, text)?;
        Ok(())
    }

    fn agent_delete(&self, i: Id) -> Result {
        let path = self.store.task_file(task_id(&i));
        fs::remove_dir_all(path.parent().expect("a task file sits in its task folder"))?;
        Ok(())
    }
}

fn task_md(title: &str, spec: SpecStatus, relations: impl Iterator<Item = Relation>) -> String {
    let relations: String = relations
        .map(|relation| format!("- {}: {}\n", relation.kind(), relation.target()))
        .collect();
    let relations = if relations.is_empty() { relations } else { format!("relations:\n{relations}") };
    format!("---\nstatus: {}\ncreated: 2026-12-12\n{relations}---\n\n# {title}\n", status(spec))
}

impl State<BacklogDriver> for SpecState {
    fn from_driver(driver: &BacklogDriver) -> Result<SpecState> {
        let Backlog { tasks, broken } = driver.store.load()?;
        let (graph, violations) = TaskGraph::parse(&tasks);
        let readable = tasks.iter().map(|task| (spec_id(task.id), File::Readable(spec_task(task))));
        let unreadable = broken.iter().map(|task| (spec_id(task.id), File::Unreadable));
        Ok(SpecState {
            files: readable.chain(unreadable).collect(),
            observed: Observation {
                broken: broken.iter().map(|task| spec_id(task.id)).collect(),
                violations: violations.iter().map(spec_violation).collect(),
                startable: tasks.iter().filter(|t| graph.can_start(t.id)).map(|t| spec_id(t.id)).collect(),
            },
        })
    }
}

impl Driver for BacklogDriver {
    type State = SpecState;

    fn step(&mut self, step: &Step) -> Result {
        switch!(step {
            init => *self = BacklogDriver::default(),
            workitStep(i) => self.workit_new(i)?,
            agentWrite(i, status, blockers, origins, unreadable) => {
                self.agent_write(i, status, blockers, origins, unreadable)?
            },
            agentDelete(i) => self.agent_delete(i)?,
        })
    }
}

#[quint_run(spec = "../../spec/backlog.qnt", max_samples = 300, max_steps = 12)]
fn list_answers_as_the_spec_says() -> impl Driver {
    BacklogDriver::default()
}
