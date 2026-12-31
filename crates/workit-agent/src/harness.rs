use std::fmt;
use std::str::FromStr;

use workit_core::{AccountName, Refused, refused};

use crate::Program;
use crate::claude::Claude;
use crate::codex::Codex;

/// A program that runs an agent on a model: Claude Code or Codex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Harness {
    Claude,
    Codex,
}

impl Harness {
    pub const ALL: [Harness; 2] = [Harness::Claude, Harness::Codex];

    /// The one agents run in when no one says which.
    pub const DEFAULT: Harness = Harness::Claude;

    /// What the account its program is signed in to outside workit is called:
    /// as the harness is.
    pub fn own_account(self) -> AccountName {
        self.to_string().parse().expect("a harness's name is an account's")
    }

    pub(crate) fn program(self) -> &'static dyn Program {
        match self {
            Harness::Claude => &Claude,
            Harness::Codex => &Codex,
        }
    }
}

impl fmt::Display for Harness {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
        })
    }
}

impl FromStr for Harness {
    type Err = Refused;

    fn from_str(name: &str) -> Result<Harness, Refused> {
        let known = Harness::ALL.map(|harness| harness.to_string()).join(", ");
        Harness::ALL.into_iter().find(|harness| harness.to_string() == name).ok_or(refused!("no harness {name:?}; one of: {known}"))
    }
}
