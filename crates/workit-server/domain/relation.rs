use serde::{Deserialize, Serialize};

use crate::domain::WorkId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Relation {
    BlockedBy(WorkId),
    DerivedFrom(WorkId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RelationKind {
    BlockedBy,
    DerivedFrom,
}

serde_plain::derive_display_from_serialize!(RelationKind);

impl RelationKind {
    pub const ALL: [RelationKind; 2] = [RelationKind::BlockedBy, RelationKind::DerivedFrom];
}

impl Relation {
    pub fn kind(self) -> RelationKind {
        match self {
            Relation::BlockedBy(_) => RelationKind::BlockedBy,
            Relation::DerivedFrom(_) => RelationKind::DerivedFrom,
        }
    }

    pub fn target(self) -> WorkId {
        match self {
            Relation::BlockedBy(target) | Relation::DerivedFrom(target) => target,
        }
    }
}
