use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use jiff::civil::Date;
use rand::RngExt;

use crate::domain::{Project, Relation, Status};

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
const LEN: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkId([u8; LEN]);

impl WorkId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> WorkId {
        let mut rng = rand::rng();
        WorkId(std::array::from_fn(|_| ALPHABET[rng.random_range(..ALPHABET.len())]))
    }
}

impl fmt::Display for WorkId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|&c| fmt::Write::write_char(f, c.into()))
    }
}

#[derive(Debug)]
pub struct InvalidWorkId(String);

impl fmt::Display for InvalidWorkId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "invalid Work id: {:?}", self.0)
    }
}

impl std::error::Error for InvalidWorkId {}

impl FromStr for WorkId {
    type Err = InvalidWorkId;

    fn from_str(s: &str) -> Result<WorkId, InvalidWorkId> {
        let chars: [u8; LEN] = s
            .as_bytes()
            .try_into()
            .map_err(|_| InvalidWorkId(s.to_owned()))?;
        if chars.iter().all(|c| ALPHABET.contains(c)) {
            Ok(WorkId(chars))
        } else {
            Err(InvalidWorkId(s.to_owned()))
        }
    }
}

serde_plain::derive_serialize_from_display!(WorkId);
serde_plain::derive_deserialize_from_fromstr!(WorkId, "a six-character Work id");

#[derive(Debug, Clone, PartialEq)]
pub struct Ticket {
    pub project: Option<Project>,
    pub title: String,
    pub status: Status,
    pub created: Date,
    pub relations: BTreeSet<Relation>,
    pub body: String,
}

impl Ticket {
    pub fn new(project: Option<Project>, title: String, today: Date) -> Ticket {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_id_reads_back_from_its_text() {
        let id = WorkId::new();
        assert_eq!(id.to_string().parse::<WorkId>().unwrap(), id);
    }

    #[test]
    fn id_text_must_be_six_alphabet_characters() {
        for text in ["k3x9p", "k3x9p2a", "k3x9po", "K3X9P2"] {
            assert!(text.parse::<WorkId>().is_err(), "{text}");
        }
    }
}
