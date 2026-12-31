//! The accounts there are on this machine, as they were read, and the rules on
//! them. It does no IO.

use workit_core::{AccountName, Refused, refused};

use crate::{Account, Harness};

/// Every harness's own account, and those a person added. A name is one
/// account's, whichever harness it is of.
pub(crate) struct Roster(Vec<Account>);

impl Roster {
    /// Of two accounts of one name, the first is taken.
    pub fn new(own: [Account; Harness::ALL.len()], added: Vec<Account>) -> Roster {
        let mut accounts = Vec::from(own);
        for account in added {
            if accounts.iter().all(|other| other.name != account.name) {
                accounts.push(account);
            }
        }
        accounts.sort_by_key(|account| (account.harness, !account.is_own(), account.name.clone()));
        Roster(accounts)
    }

    pub fn all(self) -> Vec<Account> {
        self.0
    }

    pub fn find(&self, name: &AccountName) -> Result<&Account, Refused> {
        let found = self.0.iter().find(|account| account.name == *name);
        found.ok_or(refused!("no account {name} on this machine; add it with `workit login <harness> {name}`"))
    }

    /// Whether the harness may have an account of that name.
    pub fn check_free(&self, harness: Harness, name: &AccountName) -> Result<(), Refused> {
        match self.find(name) {
            Ok(held) if held.harness != harness => Err(refused!("{name} is an account of {}; give this one another name", held.harness)),
            _ => Ok(()),
        }
    }

    /// The accounts a sandbox's programs use, one of each harness: the
    /// `chosen` one, and those of any other harness on its own.
    pub fn in_a_sandbox(&self, chosen: Option<&Account>) -> Vec<Account> {
        let own = self.0.iter().filter(|account| account.is_own());
        own.map(|own| chosen.filter(|chosen| chosen.harness == own.harness).unwrap_or(own).clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Home;

    fn account(harness: Harness, name: &str) -> Account {
        let name: AccountName = name.parse().unwrap();
        let home = Home { folder: name.to_string().into(), is_own: name == harness.own_account() };
        Account { name, harness, program: harness.to_string(), home }
    }

    fn roster(added: &[(Harness, &str)]) -> Roster {
        let own = Harness::ALL.map(|harness| account(harness, &harness.to_string()));
        Roster::new(own, added.iter().map(|(harness, name)| account(*harness, name)).collect())
    }

    fn names(accounts: Vec<Account>) -> Vec<String> {
        accounts.into_iter().map(|account| format!("{}/{}", account.harness, account.name)).collect()
    }

    #[test]
    fn each_harnesss_own_account_comes_before_those_added_to_it() {
        let roster = roster(&[(Harness::Codex, "b"), (Harness::Codex, "a"), (Harness::Claude, "z")]);
        assert_eq!(names(roster.all()), ["claude/claude", "claude/z", "codex/codex", "codex/a", "codex/b"]);
    }

    #[test]
    fn a_name_is_one_account_whichever_harness_it_is_of() {
        let roster = roster(&[(Harness::Claude, "work"), (Harness::Codex, "work"), (Harness::Codex, "claude")]);
        for name in ["work", "claude"] {
            let name = name.parse().unwrap();
            assert_eq!(roster.find(&name).unwrap().harness, Harness::Claude);
            assert!(roster.check_free(Harness::Codex, &name).is_err());
            assert!(roster.check_free(Harness::Claude, &name).is_ok());
        }
        assert!(roster.find(&"home".parse().unwrap()).is_err());
        assert_eq!(roster.all().len(), 3);
    }

    #[test]
    fn a_sandbox_has_the_chosen_account_and_the_other_harnesses_own() {
        let roster = roster(&[(Harness::Claude, "work")]);
        let chosen = roster.find(&"work".parse().unwrap()).unwrap();
        assert_eq!(names(roster.in_a_sandbox(Some(chosen))), ["claude/work", "codex/codex"]);
        assert_eq!(names(roster.in_a_sandbox(None)), ["claude/claude", "codex/codex"]);
    }
}
