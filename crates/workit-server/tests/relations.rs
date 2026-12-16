//! Replays traces of spec/relations.qnt against the core's rules for Works:
//! every Work the spec accepts, the core accepts, every one it refuses, the
//! core refuses, and the Works match after every step.

mod spec;

use std::collections::{BTreeMap, BTreeSet};

use workit_core::{Actor, Project, Relation, RelationKind, Work, work};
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
    derives_from: BTreeSet<Id>,
}

fn spec_ticket(work: &Work) -> SpecTicket {
    let targets = |kind| work.relations.iter().filter(|r| r.kind() == kind).map(|r| spec_id(r.target())).collect();
    SpecTicket {
        status: spec_status(work.status),
        blocked_by: targets(RelationKind::BlockedBy),
        derives_from: targets(RelationKind::DerivesFrom),
    }
}

fn work(spec: SpecStatus, blockers: BTreeSet<Id>, origins: BTreeSet<Id>) -> Work {
    let relations = blockers
        .iter()
        .map(|b| Relation::BlockedBy(work_id(b)))
        .chain(origins.iter().map(|o| Relation::DerivesFrom(work_id(o))))
        .collect();
    Work { status: status(spec), project: PROJECT.into(), relations }
}

/// The relations spec knows no projects; every Work is in this one.
const PROJECT: &str = "p";

struct WorksDriver {
    state: workit_core::State,
}

impl Default for WorksDriver {
    fn default() -> WorksDriver {
        let mut state = workit_core::State::default();
        state.projects.insert(PROJECT.into(), Project { name: PROJECT.parse().unwrap(), url: PROJECT.into() });
        WorksDriver { state }
    }
}

impl WorksDriver {
    /// Runs the action on a copy and keeps it only if the action succeeds,
    /// as the server does.
    fn request(
        &mut self,
        action: impl FnOnce(&mut workit_core::State) -> std::result::Result<(), workit_core::Refused>,
    ) -> std::result::Result<(), workit_core::Refused> {
        let mut next = self.state.clone();
        action(&mut next)?;
        self.state = next;
        Ok(())
    }
}

impl State<WorksDriver> for SpecState {
    fn from_driver(driver: &WorksDriver) -> Result<SpecState> {
        let works = driver.state.works.iter().map(|(id, w)| (spec_id(id), spec_ticket(w)));
        Ok(SpecState { works: works.collect() })
    }
}

impl Driver for WorksDriver {
    type State = SpecState;

    fn step(&mut self, step: &Step) -> Result {
        switch!(step {
            init => *self = WorksDriver::default(),
            create(i) => {
                let work = self::work(SpecStatus::Inbound, BTreeSet::new(), BTreeSet::new());
                self.request(|state| work::create(state, work_id(&i), work))?
            },
            apply(i, status, blockers, origins) => {
                let work = self::work(status, blockers, origins);
                self.request(|state| work::apply(state, &Actor::Outside, work_id(&i), work))?
            },
            applyRefused(i, status, blockers, origins) => {
                let work = self::work(status, blockers, origins);
                let refused = self.request(|state| work::apply(state, &Actor::Outside, work_id(&i), work));
                anyhow::ensure!(refused.is_err(), "the spec refuses this Work but the core took it");
            },
        })
    }
}

#[quint_run(spec = "../../spec/relations.qnt", max_samples = 300, max_steps = 12)]
fn works_keep_relations_as_the_spec_says() -> impl Driver {
    WorksDriver::default()
}
