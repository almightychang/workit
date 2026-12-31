//! The ids things go by: short random ones workit makes up for Works,
//! projects and sandboxes, the agent's own for sessions, the folder a
//! workspace is, and the address a project is cloned from.

use rand::RngExt;
use serde::{Deserialize, Serialize};

macro_rules! id {
    ($(#[$about:meta])* $id:ident) => {
        $(#[$about])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $id(String);

        impl $id {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl PartialEq<&str> for $id {
            fn eq(&self, text: &&str) -> bool {
                self.0 == *text
            }
        }

        impl From<&str> for $id {
            fn from(text: &str) -> $id {
                $id(text.to_owned())
            }
        }

        impl std::str::FromStr for $id {
            type Err = std::convert::Infallible;

            fn from_str(text: &str) -> Result<$id, Self::Err> {
                Ok(text.into())
            }
        }

        impl std::fmt::Display for $id {
            fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

id!(WorkId);
id!(ProjectId);
id!(SandboxId);
id!(SessionId);
id!(Url);
id!(
    /// A folder to work in, by its path under workit's home. It knows nothing
    /// of whose it is or of what runs in it.
    Workspace
);

impl WorkId {
    pub const LEN: usize = 6;

    #[allow(clippy::new_without_default)]
    pub fn new() -> WorkId {
        WorkId(random(WorkId::LEN))
    }
}

impl ProjectId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> ProjectId {
        ProjectId(random(6))
    }
}

impl SandboxId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> SandboxId {
        SandboxId(random(8))
    }
}

impl SessionId {
    /// A new conversation's id, in the form `claude --session-id` takes.
    #[allow(clippy::new_without_default)]
    pub fn new() -> SessionId {
        SessionId(uuid::Uuid::new_v4().to_string())
    }
}

fn random(len: usize) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let mut rng = rand::rng();
    (0..len).map(|_| char::from(ALPHABET[rng.random_range(..ALPHABET.len())])).collect()
}
