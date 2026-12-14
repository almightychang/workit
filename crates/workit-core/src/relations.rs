use std::collections::{BTreeMap, BTreeSet};

use crate::{Refused, RelationKind, Ticket, WorkId, refused};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    #[error("{from}: {kind} {target}, which is not a Work")]
    MissingTarget { kind: RelationKind, from: WorkId, target: WorkId },
    #[error("{through}: {kind} leads back to itself")]
    Cycle { kind: RelationKind, through: WorkId },
}

/// Every Work's ticket. Relations are information: they are only kept well
/// formed, and nothing else depends on them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Works {
    tickets: BTreeMap<WorkId, Ticket>,
}

impl Works {
    pub fn new(tickets: BTreeMap<WorkId, Ticket>) -> Works {
        Works { tickets }
    }

    pub fn tickets(&self) -> &BTreeMap<WorkId, Ticket> {
        &self.tickets
    }

    pub fn ticket(&self, id: WorkId) -> Result<&Ticket, Refused> {
        self.tickets.get(&id).ok_or(refused!("no Work {id}"))
    }

    pub fn create(&mut self, id: WorkId, ticket: Ticket) -> Result<(), Refused> {
        self.accepts_new(id, &ticket)?;
        self.insert(id, ticket);
        Ok(())
    }

    /// Takes the whole ticket in place of the current one.
    pub fn apply(&mut self, id: WorkId, ticket: Ticket) -> Result<(), Refused> {
        self.accepts(id, &ticket)?;
        self.insert(id, ticket);
        Ok(())
    }

    pub fn accepts_new(&self, id: WorkId, ticket: &Ticket) -> Result<(), Refused> {
        if self.tickets.contains_key(&id) {
            return Err(refused!("Work {id} already exists"));
        }
        self.keeps_shape(id, ticket)
    }

    /// A finished Work only reopens, and relations stay well formed.
    pub fn accepts(&self, id: WorkId, ticket: &Ticket) -> Result<(), Refused> {
        if self.ticket(id)?.status.is_finished() && ticket.status.is_finished() {
            return Err(refused!("{id} is finished; reopen it first"));
        }
        self.keeps_shape(id, ticket)
    }

    pub(crate) fn insert(&mut self, id: WorkId, ticket: Ticket) {
        self.tickets.insert(id, ticket);
    }

    fn keeps_shape(&self, id: WorkId, ticket: &Ticket) -> Result<(), Refused> {
        let mut candidate = self.clone();
        candidate.insert(id, ticket.clone());
        let problems = candidate.problems();
        if problems.is_empty() { Ok(()) } else { Err(refused!("{}", problems.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))) }
    }

    pub fn is_finished(&self, id: WorkId) -> bool {
        self.tickets.get(&id).is_some_and(|ticket| ticket.status.is_finished())
    }

    /// Shown while any blocker is unfinished, Done and Closed alike.
    pub fn is_blocked(&self, id: WorkId) -> bool {
        self.targets(id, RelationKind::BlockedBy)
            .any(|blocker| self.tickets.contains_key(&blocker) && !self.is_finished(blocker))
    }

    fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        for kind in RelationKind::ALL {
            for &from in self.tickets.keys() {
                problems.extend(
                    self.targets(from, kind)
                        .filter(|target| !self.tickets.contains_key(target))
                        .map(|target| Problem::MissingTarget { kind, from, target }),
                );
                if self.leads_back(kind, from) {
                    problems.push(Problem::Cycle { kind, through: from });
                }
            }
        }
        problems
    }

    fn targets(&self, id: WorkId, kind: RelationKind) -> impl Iterator<Item = WorkId> + '_ {
        let relations = self.tickets.get(&id).into_iter().flat_map(|ticket| &ticket.relations);
        relations.filter(move |r| r.kind() == kind).map(|r| r.target())
    }

    fn leads_back(&self, kind: RelationKind, start: WorkId) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending: Vec<WorkId> = self.targets(start, kind).collect();
        while let Some(id) = pending.pop() {
            if id == start {
                return true;
            }
            if seen.insert(id) {
                pending.extend(self.targets(id, kind));
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Relation::{BlockedBy, DerivedFrom};
    use crate::{Relation, Status};

    fn id(name: &str) -> WorkId {
        name.parse().unwrap()
    }

    fn ticket(status: Status, relations: Vec<Relation>) -> Ticket {
        let mut ticket = Ticket::new(None, "title".into(), jiff::civil::date(2026, 12, 1));
        ticket.status = status;
        ticket.relations = relations.into_iter().collect();
        ticket
    }

    #[test]
    fn each_kind_reports_its_own_missing_targets_and_cycles() {
        let works = Works::new(BTreeMap::from([
            (id("aaaaaa"), ticket(Status::ToDo, vec![BlockedBy(id("bbbbbb"))])),
            (id("bbbbbb"), ticket(Status::ToDo, vec![BlockedBy(id("aaaaaa")), DerivedFrom(id("aaaaaa"))])),
            (id("cccccc"), ticket(Status::ToDo, vec![DerivedFrom(id("zzzzzz"))])),
        ]));
        assert_eq!(
            works.problems(),
            [
                Problem::Cycle { kind: RelationKind::BlockedBy, through: id("aaaaaa") },
                Problem::Cycle { kind: RelationKind::BlockedBy, through: id("bbbbbb") },
                Problem::MissingTarget {
                    kind: RelationKind::DerivedFrom,
                    from: id("cccccc"),
                    target: id("zzzzzz"),
                },
            ],
        );
    }
}
