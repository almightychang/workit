//! The accounts agents work on: a harness, the program that runs an
//! agent, signed in to by a person, under a name of its own on this machine.
//! A conversation is kept with the account it was held on, so an agent stays
//! on the account it started with.

use std::fmt;
use std::str::FromStr;

use crate::{Refused, refused};

/// What an account is called: letters, digits, `-` and `_`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountName(String);

serde_plain::derive_serialize_from_display!(AccountName);
serde_plain::derive_deserialize_from_fromstr!(AccountName, "an account's name");

impl FromStr for AccountName {
    type Err = Refused;

    fn from_str(name: &str) -> Result<AccountName, Refused> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        match !name.is_empty() && name.chars().all(allowed) {
            true => Ok(AccountName(name.to_owned())),
            false => Err(refused!("{name:?} is not an account name: letters, digits, '-' and '_'")),
        }
    }
}

impl fmt::Display for AccountName {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_reads_as_it_is_written_and_names_one_folder() {
        for account in ["claude", "work-2"] {
            assert_eq!(account.parse::<AccountName>().unwrap().to_string(), account);
        }
        for account in ["", "..", "claude/work"] {
            assert!(account.parse::<AccountName>().is_err(), "{account}");
        }
    }
}
