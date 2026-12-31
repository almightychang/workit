//! A Work's facts the rules decide on: its status, its project and how it
//! relates to other Works. Its title and body are for people, and the
//! server keeps them.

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
    /// A new Work in the project: inbound, related to nothing.
    pub fn new(project: ProjectId) -> Work {
        Work { status: Status::default(), project, relations: BTreeSet::new() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
/// Where a Work is, as a person treats it: not wanted yet, meant to be done,
/// being done, sent out and waiting for an answer, or done.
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

/// Relations are information: they are only kept well formed, and nothing
/// else depends on them.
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

    /// The relation of this kind to the target.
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

/// Where a request comes from, as the server tells: from outside every
/// sandbox, from inside one, or from workit itself, on what it saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Outside,
    Inside(SandboxId),
    System,
}

/// The folder that holds the Works' workspaces, under workit's home.
pub const WORKSPACES: &str = "workspaces";

impl WorkId {
    /// The one its agent and a person's shells work in.
    pub fn workspace(&self) -> Workspace {
        format!("{WORKSPACES}/{self}").as_str().into()
    }

    /// The git branch its commits go to.
    pub fn branch(&self) -> String {
        format!("workit/{self}")
    }
}

/// Adds the Work.
pub fn create(state: &mut State, id: WorkId, work: Work) -> Result<(), Refused> {
    if state.works.contains_key(&id) {
        return Err(refused!("Work {id} already exists"));
    }
    project::check_known(state, &work.project)?;
    put(state, id, work)
}

/// Takes the Work's facts in place of the current ones. While its agent
/// runs, only the Work's own sandboxes or workit itself may change them; while it has a
/// workspace it stays in its project; a finished Work only reopens.
/// Finishing it releases the Work if nothing holds it.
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

/// workit moves the Work on what it saw, if it stands where that moves it
/// from.
pub fn move_on(state: &mut State, id: &WorkId, from: &[Status], to: Status) -> Result<(), Refused> {
    let work = state.work(id)?;
    if !from.contains(&work.status) {
        return Ok(());
    }
    let moved = Work { status: to, ..work.clone() };
    apply(state, &Actor::System, id.clone(), moved)
}

/// While its agent runs, only the Work's own sandboxes or workit itself
/// may change it.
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

/// Takes the Work as long as every relation leads to a Work and none leads
/// back to where it started.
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
