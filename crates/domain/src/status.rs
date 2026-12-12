use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    #[default]
    Backlog,
    ToDo,
    InProgress,
    InReview,
    Done,
    Closed,
}

impl Status {
    pub const ALL: [Status; 6] = [
        Status::Backlog,
        Status::ToDo,
        Status::InProgress,
        Status::InReview,
        Status::Done,
        Status::Closed,
    ];

    pub fn is_finished(self) -> bool {
        matches!(self, Status::Done | Status::Closed)
    }
}

serde_plain::derive_display_from_serialize!(Status);
serde_plain::derive_fromstr_from_deserialize!(Status);
