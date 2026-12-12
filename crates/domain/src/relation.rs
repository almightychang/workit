use serde::{Deserialize, Serialize};

use crate::TaskId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Relation {
    BlockedBy(TaskId),
    DerivedFrom(TaskId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RelationKind {
    BlockedBy,
    DerivedFrom,
}

serde_plain::derive_display_from_serialize!(RelationKind);

impl Relation {
    pub fn kind(self) -> RelationKind {
        match self {
            Relation::BlockedBy(_) => RelationKind::BlockedBy,
            Relation::DerivedFrom(_) => RelationKind::DerivedFrom,
        }
    }

    pub fn target(self) -> TaskId {
        match self {
            Relation::BlockedBy(target) | Relation::DerivedFrom(target) => target,
        }
    }
}
