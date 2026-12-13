//! What both spec drivers share: the spec's names for statuses and Works.

use workit_server::domain::{Status, WorkId};
use serde::Deserialize;

pub type Id = String;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(tag = "tag")]
pub enum SpecStatus {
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

pub fn status(spec: SpecStatus) -> Status {
    STATUSES.iter().find(|(s, _)| *s == spec).expect("every spec status has a twin").1
}

pub fn spec_status(status: Status) -> SpecStatus {
    STATUSES.iter().find(|(_, s)| *s == status).expect("every status has a twin").0
}

pub fn work_id(id: &Id) -> WorkId {
    id.repeat(6).parse().expect("spec Work ids are single id characters")
}

pub fn spec_id(id: WorkId) -> Id {
    id.to_string()[..1].to_owned()
}
