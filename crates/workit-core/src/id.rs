//! The ids things go by. Works and projects get short random ids workit
//! makes up; sandboxes and sessions get ids their programs are told.

use std::fmt;

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
const LEN: usize = 6;

#[derive(Debug)]
pub struct InvalidId {
    what: &'static str,
    text: String,
}

impl fmt::Display for InvalidId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "invalid {} id: {:?}", self.what, self.text)
    }
}

impl std::error::Error for InvalidId {}

macro_rules! random_id {
    ($id:ident, $what:literal) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $id([u8; LEN]);

        impl $id {
            #[allow(clippy::new_without_default)]
            pub fn new() -> $id {
                use rand::RngExt;
                let mut rng = rand::rng();
                $id(std::array::from_fn(|_| ALPHABET[rng.random_range(..ALPHABET.len())]))
            }
        }

        impl fmt::Display for $id {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                self.0.iter().try_for_each(|&c| fmt::Write::write_char(f, c.into()))
            }
        }

        impl std::str::FromStr for $id {
            type Err = InvalidId;

            fn from_str(s: &str) -> Result<$id, InvalidId> {
                let invalid = || InvalidId { what: $what, text: s.to_owned() };
                let chars: [u8; LEN] = s.as_bytes().try_into().map_err(|_| invalid())?;
                if chars.iter().all(|c| ALPHABET.contains(c)) { Ok($id(chars)) } else { Err(invalid()) }
            }
        }
    };
}

random_id!(WorkId, "Work");
random_id!(ProjectId, "project");

serde_plain::derive_serialize_from_display!(WorkId);
serde_plain::derive_deserialize_from_fromstr!(WorkId, "a six-character Work id");

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SandboxId(String);

/// The agent's own id for a conversation, as `claude --resume` takes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(String);

/// Where a project is cloned from, as `git clone` takes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Url(String);

macro_rules! text_id {
    ($id:ident) => {
        impl From<&str> for $id {
            fn from(text: &str) -> $id {
                $id(text.to_owned())
            }
        }

        impl fmt::Display for $id {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

text_id!(SandboxId);
text_id!(SessionId);
text_id!(Url);

impl SandboxId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> SandboxId {
        use rand::RngExt;
        const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let mut rng = rand::rng();
        SandboxId((0..8).map(|_| char::from(ALPHABET[rng.random_range(..ALPHABET.len())])).collect())
    }
}

impl SessionId {
    /// A new conversation's id, in the form `claude --session-id` takes.
    #[allow(clippy::new_without_default)]
    pub fn new() -> SessionId {
        SessionId(uuid::Uuid::new_v4().to_string())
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
