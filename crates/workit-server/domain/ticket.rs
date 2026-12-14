use std::collections::BTreeSet;

use jiff::civil::Date;

use crate::domain::{ProjectId, Relation, Status};

#[derive(Debug, Clone, PartialEq)]
pub struct Ticket {
    pub project: Option<ProjectId>,
    pub title: String,
    pub status: Status,
    pub created: Date,
    pub relations: BTreeSet<Relation>,
    pub body: String,
}

impl Ticket {
    pub fn new(project: Option<ProjectId>, title: String, today: Date) -> Ticket {
        Ticket {
            project,
            title,
            status: Status::default(),
            created: today,
            relations: BTreeSet::new(),
            body: String::new(),
        }
    }
}
