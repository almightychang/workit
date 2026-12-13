//! Replays traces of spec/relations.qnt against Works: every ticket the spec
//! accepts, Works accepts, every one it refuses, Works refuses, and the
//! tickets match after every step.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use workit_server::domain::{Relation, RelationKind, Ticket, Works};
use quint_connect::*;
use serde::Deserialize;
use spec::{Id, SpecStatus, spec_id, spec_status, status, work_id};

#[derive(Debug, PartialEq, Deserialize)]
struct SpecState {
    works: BTreeMap<Id, SpecTicket>,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpecTicket {
    status: SpecStatus,
    blocked_by: BTreeSet<Id>,
    derived_from: BTreeSet<Id>,
}

fn spec_ticket(ticket: &Ticket) -> SpecTicket {
    let targets = |kind| ticket.relations.iter().filter(|r| r.kind() == kind).map(|r| spec_id(r.target())).collect();
    SpecTicket {
        status: spec_status(ticket.status),
        blocked_by: targets(RelationKind::BlockedBy),
        derived_from: targets(RelationKind::DerivedFrom),
    }
}

fn ticket(spec: SpecStatus, blockers: BTreeSet<Id>, origins: BTreeSet<Id>) -> Ticket {
    let mut ticket = Ticket::new(None, "title".into(), jiff::civil::date(2026, 12, 13));
    ticket.status = status(spec);
    ticket.relations = blockers
        .iter()
        .map(|b| Relation::BlockedBy(work_id(b)))
        .chain(origins.iter().map(|o| Relation::DerivedFrom(work_id(o))))
        .collect();
    ticket
}

#[derive(Default)]
struct WorksDriver {
    works: Works,
}

impl State<WorksDriver> for SpecState {
    fn from_driver(driver: &WorksDriver) -> Result<SpecState> {
        let works = driver.works.tickets().iter().map(|(&id, t)| (spec_id(id), spec_ticket(t)));
        Ok(SpecState { works: works.collect() })
    }
}

impl Driver for WorksDriver {
    type State = SpecState;

    fn step(&mut self, step: &Step) -> Result {
        switch!(step {
            init => *self = WorksDriver::default(),
            create(i) => {
                self.works.create(work_id(&i), ticket(SpecStatus::Backlog, BTreeSet::new(), BTreeSet::new()))?
            },
            apply(i, status, blockers, origins) => {
                self.works.apply(work_id(&i), ticket(status, blockers, origins))?
            },
            applyRefused(i, status, blockers, origins) => {
                let refused = self.works.apply(work_id(&i), ticket(status, blockers, origins));
                anyhow::ensure!(refused.is_err(), "the spec refuses this ticket but Works took it");
            },
        })
    }
}

#[quint_run(spec = "../../spec/relations.qnt", max_samples = 300, max_steps = 12)]
fn works_keep_relations_as_the_spec_says() -> impl Driver {
    WorksDriver::default()
}
