use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::{RelationKind, Status, Task, TaskId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Violation {
    UnresolvedTarget { kind: RelationKind, from: TaskId, target: TaskId },
    Cycle { kind: RelationKind, through: TaskId },
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Violation::UnresolvedTarget { kind, from, target } => {
                write!(f, "{from}: {kind} {target}, which is not a readable task")
            }
            Violation::Cycle { kind, through } => {
                write!(f, "{through}: {kind} leads back to itself")
            }
        }
    }
}

pub struct TaskGraph {
    status: BTreeMap<TaskId, Status>,
    blocked: Dag,
}

impl TaskGraph {
    pub fn parse(tasks: &[Task]) -> (TaskGraph, Vec<Violation>) {
        let (blocked, mut violations) = Dag::parse(RelationKind::BlockedBy, tasks);
        let (_derived, derived_violations) = Dag::parse(RelationKind::DerivedFrom, tasks);
        violations.extend(derived_violations);
        let status = tasks.iter().map(|task| (task.id, task.status)).collect();
        (TaskGraph { status, blocked }, violations)
    }

    pub fn can_start(&self, id: TaskId) -> bool {
        match self.blocked.nodes.get(&id) {
            Some(Node::Edges(blockers)) => blockers.iter().all(|b| self.status[b].is_finished()),
            Some(Node::Broken) | None => false,
        }
    }
}

enum Node {
    Edges(Vec<TaskId>),
    Broken,
}

struct Dag {
    nodes: BTreeMap<TaskId, Node>,
}

impl Dag {
    fn parse(kind: RelationKind, tasks: &[Task]) -> (Dag, Vec<Violation>) {
        let written: BTreeMap<TaskId, Vec<TaskId>> = tasks
            .iter()
            .map(|task| {
                let targets = task.relations.iter().filter(|r| r.kind() == kind);
                (task.id, targets.map(|r| r.target()).collect())
            })
            .collect();
        let mut violations = Vec::new();
        let mut nodes = BTreeMap::new();
        for (&from, targets) in &written {
            let mut found: Vec<Violation> = targets
                .iter()
                .filter(|target| !written.contains_key(target))
                .map(|&target| Violation::UnresolvedTarget { kind, from, target })
                .collect();
            if leads_back(&written, from) {
                found.push(Violation::Cycle { kind, through: from });
            }
            let node = if found.is_empty() { Node::Edges(targets.clone()) } else { Node::Broken };
            nodes.insert(from, node);
            violations.extend(found);
        }
        (Dag { nodes }, violations)
    }
}

fn leads_back(written: &BTreeMap<TaskId, Vec<TaskId>>, start: TaskId) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = written[&start].clone();
    while let Some(id) = pending.pop() {
        if id == start {
            return true;
        }
        if seen.insert(id)
            && let Some(next) = written.get(&id)
        {
            pending.extend(next);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Relation::{BlockedBy, DerivedFrom};
    use crate::Relation;

    fn id(name: &str) -> TaskId {
        name.parse().unwrap()
    }

    fn task(name: &str, status: Status, relations: Vec<Relation>) -> Task {
        let mut task = Task::new(id(name), None, name.into(), jiff::civil::date(2026, 12, 1));
        task.status = status;
        task.relations = relations;
        task
    }

    #[test]
    fn each_kind_reports_its_own_problems_and_breaks_only_its_own_space() {
        let tasks = [
            task("aaaaaa", Status::ToDo, vec![BlockedBy(id("bbbbbb"))]),
            task("bbbbbb", Status::ToDo, vec![BlockedBy(id("cccccc")), DerivedFrom(id("aaaaaa"))]),
            task("cccccc", Status::ToDo, vec![BlockedBy(id("bbbbbb"))]),
            task("dddddd", Status::ToDo, vec![BlockedBy(id("zzzzzz"))]),
            task("eeeeee", Status::ToDo, vec![DerivedFrom(id("zzzzzz"))]),
        ];
        let (graph, violations) = TaskGraph::parse(&tasks);
        assert_eq!(
            violations,
            [
                Violation::Cycle { kind: RelationKind::BlockedBy, through: id("bbbbbb") },
                Violation::Cycle { kind: RelationKind::BlockedBy, through: id("cccccc") },
                Violation::UnresolvedTarget {
                    kind: RelationKind::BlockedBy,
                    from: id("dddddd"),
                    target: id("zzzzzz"),
                },
                Violation::UnresolvedTarget {
                    kind: RelationKind::DerivedFrom,
                    from: id("eeeeee"),
                    target: id("zzzzzz"),
                },
            ],
        );
        let startable: Vec<_> = tasks.iter().filter(|t| graph.can_start(t.id)).map(|t| t.id).collect();
        assert_eq!(startable, [id("eeeeee")]);
    }

    #[test]
    fn waiting_on_a_broken_task_ends_when_that_task_is_finished() {
        let tasks = [
            task("aaaaaa", Status::ToDo, vec![BlockedBy(id("bbbbbb"))]),
            task("bbbbbb", Status::Done, vec![BlockedBy(id("cccccc"))]),
            task("cccccc", Status::ToDo, vec![BlockedBy(id("bbbbbb"))]),
        ];
        let (graph, _) = TaskGraph::parse(&tasks);
        assert!(graph.can_start(id("aaaaaa")));
        assert!(!graph.can_start(id("cccccc")));
    }
}
