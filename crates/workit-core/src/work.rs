use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{ProjectId, Refused, SandboxId, State, WorkId, Workspace, lifecycle, project, refused};

#[derive(Debug, Clone, PartialEq)]
pub struct Work {
    pub status: Status,
    pub project: ProjectId,
    pub relations: BTreeSet<Relation>,
}

impl Work {
    pub fn new(project: ProjectId) -> Work {
        Work { status: Status::default(), project, relations: BTreeSet::new() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    #[default]
    Inbound,
    Queued,
    Processing,
    Outbound,
    Done,
}

impl Status {
    pub const ALL: [Status; 5] = [Status::Inbound, Status::Queued, Status::Processing, Status::Outbound, Status::Done];

    pub fn is_finished(self) -> bool {
        self == Status::Done
    }
}

serde_plain::derive_display_from_serialize!(Status);
serde_plain::derive_fromstr_from_deserialize!(Status);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Relation {
    BlockedBy(WorkId),
    DerivesFrom(WorkId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RelationKind {
    BlockedBy,
    DerivesFrom,
}

serde_plain::derive_display_from_serialize!(RelationKind);

impl RelationKind {
    pub const ALL: [RelationKind; 2] = [RelationKind::BlockedBy, RelationKind::DerivesFrom];

    pub fn to(self, target: WorkId) -> Relation {
        match self {
            RelationKind::BlockedBy => Relation::BlockedBy(target),
            RelationKind::DerivesFrom => Relation::DerivesFrom(target),
        }
    }
}

impl Relation {
    pub fn kind(&self) -> RelationKind {
        match self {
            Relation::BlockedBy(_) => RelationKind::BlockedBy,
            Relation::DerivesFrom(_) => RelationKind::DerivesFrom,
        }
    }

    pub fn target(&self) -> &WorkId {
        match self {
            Relation::BlockedBy(target) | Relation::DerivesFrom(target) => target,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Outside,
    Inside(SandboxId),
    System,
}

pub const WORKSPACES: &str = "workspaces";

impl WorkId {
    pub fn workspace(&self) -> Workspace {
        format!("{WORKSPACES}/{self}").as_str().into()
    }

    pub fn branch(&self) -> String {
        format!("workit/{self}")
    }
}

pub fn create(state: &mut State, id: WorkId, work: Work) -> Result<(), Refused> {
    if state.works.contains_key(&id) {
        return Err(refused!("Work {id} already exists"));
    }
    project::check_known(state, &work.project)?;
    put(state, id, work)
}

pub fn apply(state: &mut State, actor: &Actor, id: WorkId, work: Work) -> Result<(), Refused> {
    let current = state.work(&id)?;
    let moves = current.project != work.project;
    if current.status.is_finished() && work.status.is_finished() {
        return Err(refused!("{id} is finished; reopen it first"));
    }
    check_changer(state, actor, &id)?;
    project::check_known(state, &work.project)?;
    if moves && state.is_active(&id) {
        return Err(refused!("{id} has a workspace; it stays in its project until released"));
    }
    put(state, id.clone(), work)?;
    lifecycle::settle(state, &id);
    Ok(())
}

pub fn move_on(state: &mut State, id: &WorkId, from: &[Status], to: Status) -> Result<(), Refused> {
    let work = state.work(id)?;
    if !from.contains(&work.status) {
        return Ok(());
    }
    let moved = Work { status: to, ..work.clone() };
    apply(state, &Actor::System, id.clone(), moved)
}

pub(crate) fn check_changer(state: &State, actor: &Actor, id: &WorkId) -> Result<(), Refused> {
    state.work(id)?;
    if state.is_running(id) && !is_inside(state, actor, id) && *actor != Actor::System {
        return Err(refused!("{id}'s agent is running; change it from one of its sandboxes"));
    }
    Ok(())
}

fn is_inside(state: &State, actor: &Actor, id: &WorkId) -> bool {
    matches!(actor, Actor::Inside(sandbox) if state.running(sandbox).is_ok_and(|sandbox| sandbox.workspace == id.workspace()))
}

fn put(state: &mut State, id: WorkId, work: Work) -> Result<(), Refused> {
    state.works.insert(id, work);
    let works = &state.works;
    let mut problems = Vec::new();
    for kind in RelationKind::ALL {
        for from in works.keys() {
            for target in targets(works, from, kind).filter(|target| !works.contains_key(*target)) {
                problems.push(format!("{from}: {kind} {target}, which is not a Work"));
            }
            if leads_back(works, kind, from) {
                problems.push(format!("{from}: {kind} leads back to itself"));
            }
        }
    }
    if problems.is_empty() { Ok(()) } else { Err(refused!("{}", problems.join("; "))) }
}

fn targets<'a>(
    works: &'a BTreeMap<WorkId, Work>,
    id: &WorkId,
    kind: RelationKind,
) -> impl Iterator<Item = &'a WorkId> {
    let relations = works.get(id).into_iter().flat_map(|work| &work.relations);
    relations.filter(move |relation| relation.kind() == kind).map(Relation::target)
}

fn leads_back(works: &BTreeMap<WorkId, Work>, kind: RelationKind, start: &WorkId) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending: Vec<&WorkId> = targets(works, start, kind).collect();
    while let Some(id) = pending.pop() {
        if id == start {
            return true;
        }
        if seen.insert(id) {
            pending.extend(targets(works, id, kind));
        }
    }
    false
}
