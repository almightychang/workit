//! What both spec drivers share: the spec's names for statuses and Works.

use workit_core::{Status, WorkId};
use serde::Deserialize;

pub type Id = String;

/// The spec's statuses, each the twin of the Status of the same name.
macro_rules! twins {
    ($($status:ident),*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
        #[serde(tag = "tag")]
        pub enum SpecStatus {
            $($status),*
        }

        pub fn status(spec: SpecStatus) -> Status {
            match spec {
                $(SpecStatus::$status => Status::$status),*
            }
        }

        pub fn spec_status(status: Status) -> SpecStatus {
            match status {
                $(Status::$status => SpecStatus::$status),*
            }
        }
    };
}

twins!(Inbound, Queued, Processing, Outbound, Done);

pub fn work_id(id: &Id) -> WorkId {
    id.repeat(6).as_str().into()
}

pub fn spec_id(id: &WorkId) -> Id {
    id.to_string()[..1].to_owned()
}
