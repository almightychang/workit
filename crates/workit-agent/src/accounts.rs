//! The accounts there are on this machine, as they were read, and the rules on
//! them. It does no IO.

use workit_core::{self as core, AccountName, Refused, refused};

use crate::{Access, Account, Agent, Harness};

/// Every harness's own account, and those a person added.
pub struct Accounts {
    own: [Account; Harness::ALL.len()],
    added: Vec<Account>,
}

impl Accounts {
    pub(crate) fn new(own: [Account; Harness::ALL.len()], mut added: Vec<Account>) -> Accounts {
        added.sort_by_key(|account| account.name.clone());
        Accounts { own, added }
    }

    /// By harness, its own first.
    pub fn all(&self) -> Vec<&Account> {
        let added = |harness| self.added.iter().filter(move |account| account.harness == harness);
        self.own.iter().flat_map(|own| [own].into_iter().chain(added(own.harness))).collect()
    }

    /// The account the harness uses outside workit.
    pub fn own(&self, harness: Harness) -> &Account {
        self.own.iter().find(|account| account.harness == harness).expect("every harness has its own")
    }

    /// The account of that name, refused if there is none or more than one.
    pub fn find(&self, name: &AccountName) -> Result<&Account, Refused> {
        match self.named(name)[..] {
            [account] => Ok(account),
            [] => Err(refused!("no account {name} on this machine; add it with `workit login <harness> {name}`")),
            [one, other, ..] => {
                let (one, other) = (one.home.folder().display(), other.home.folder().display());
                Err(refused!("two accounts are called {name}: {one} and {other}; rename one of the folders"))
            }
        }
    }

    /// The agent of the record, to run on its account; refused if that
    /// cannot be found.
    pub fn agent(&self, record: &core::Agent) -> Result<Box<dyn Agent>, Refused> {
        let account = self.find(&record.account)?;
        Ok(account.harness.adapter().agent(account.clone(), record.session.clone()))
    }

    /// What a sandbox gives its programs: the account of the agent it is
    /// for, if it is for one, and any other harness's own.
    pub fn access(&self, record: Option<&core::Agent>) -> Result<Access, Refused> {
        let chosen = record.map(|record| self.find(&record.account)).transpose()?;
        let used = self.own.iter().map(|own| chosen.filter(|chosen| chosen.harness == own.harness).unwrap_or(own));
        Ok(Access(used.cloned().collect()))
    }

    /// Whether the harness may have an account of that name.
    pub(crate) fn check_free(&self, harness: Harness, name: &AccountName) -> Result<(), Refused> {
        match self.named(name).into_iter().find(|account| account.harness != harness) {
            Some(held) => Err(refused!("{name} is an account of {}; give this one another name", held.harness)),
            None => Ok(()),
        }
    }

    fn named(&self, name: &AccountName) -> Vec<&Account> {
        self.all().into_iter().filter(|account| account.name == *name).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Home;

    fn accounts(added: &[(Harness, &str)]) -> Accounts {
        let account = |harness: Harness, name: AccountName, home| Account { name, harness, program: harness.to_string(), home };
        let own = Harness::ALL.map(|harness| account(harness, harness.own_account(), Home::Own(format!("/own/{harness}").into())));
        let added = added.iter().map(|(harness, name)| {
            let home = Home::Added { folder: format!("/{harness}/{name}").into(), own: format!("/own/{harness}").into() };
            account(*harness, name.parse().unwrap(), home)
        });
        Accounts::new(own, added.collect())
    }

    fn names<'a>(accounts: impl IntoIterator<Item = &'a Account>) -> Vec<String> {
        accounts.into_iter().map(|account| format!("{}/{}", account.harness, account.name)).collect()
    }

    #[test]
    fn each_harnesss_own_account_comes_before_those_added_to_it() {
        let accounts = accounts(&[(Harness::Codex, "b"), (Harness::Codex, "a"), (Harness::Claude, "z")]);
        assert_eq!(names(accounts.all()), ["claude/claude", "claude/z", "codex/codex", "codex/a", "codex/b"]);
    }

    #[test]
    fn a_name_is_one_account_whichever_harness_it_is_of() {
        let accounts = accounts(&[(Harness::Claude, "work")]);
        for name in ["work", "claude"] {
            let name = name.parse().unwrap();
            assert_eq!(accounts.find(&name).unwrap().harness, Harness::Claude);
            assert!(accounts.check_free(Harness::Codex, &name).is_err());
            assert!(accounts.check_free(Harness::Claude, &name).is_ok());
        }
        assert!(accounts.find(&"home".parse().unwrap()).is_err());
    }

    #[test]
    fn a_name_two_accounts_have_is_refused_and_both_are_named() {
        let accounts = accounts(&[(Harness::Claude, "work"), (Harness::Codex, "work"), (Harness::Codex, "home")]);
        let why = accounts.find(&"work".parse().unwrap()).unwrap_err().to_string();
        assert!(why.contains("/claude/work") && why.contains("/codex/work"), "{why}");
        assert!(accounts.find(&"home".parse().unwrap()).is_ok(), "the others are used as before");
    }

    #[test]
    fn a_sandbox_has_its_agents_account_and_the_other_harnesses_own() {
        let accounts = accounts(&[(Harness::Claude, "work")]);
        let record = core::Agent { account: "work".parse().unwrap(), session: "s".into(), is_running: true };
        assert_eq!(names(&accounts.access(Some(&record)).unwrap().0), ["claude/work", "codex/codex"]);
        assert_eq!(names(&accounts.access(None).unwrap().0), ["claude/claude", "codex/codex"]);
    }
}
