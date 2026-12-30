//! The accounts on this machine. An account is a folder: a harness
//! keeps its sign-in and conversations there, and links to the settings in
//! its own home. A harness's own account is that home itself.
//! The folders keep accounts apart; they keep no secret from an agent, whose
//! sandbox reads them all.

use std::error::Error;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use workit_core::{Account, Refused, refused};

use crate::claude::Claude;
use crate::codex::Codex;
use crate::{Access, Agent, Files, Harness, Home, TerminalAgent};

#[derive(Clone)]
pub struct Accounts {
    /// The home directory, holding each harness's own.
    pub user_home: PathBuf,
    /// Holds a folder for every other account, as `<harness>/<name>`.
    pub folder: PathBuf,
    /// Holds the programs; empty, they are found on the PATH.
    pub programs: PathBuf,
}

impl Accounts {
    /// Every harness's own account, and those a person added.
    pub fn all(&self) -> Vec<(Harness, Account)> {
        Harness::ALL.into_iter().flat_map(|harness| self.of(harness).into_iter().map(move |account| (harness, account))).collect()
    }

    fn of(&self, harness: Harness) -> Vec<Account> {
        let folders = fs::read_dir(self.folder.join(harness.to_string())).into_iter().flatten().flatten();
        let named = folders.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
        let mut added: Vec<Account> = named.filter(|account| self.harness_of(account) == Some(harness)).collect();
        added.sort();
        [harness.own_account()].into_iter().chain(added).collect()
    }

    /// The harness the account is one of; none if no one added it.
    fn harness_of(&self, account: &Account) -> Option<Harness> {
        let own = Harness::ALL.into_iter().find(|harness| harness.own_account() == *account);
        own.or_else(|| Harness::ALL.into_iter().find(|harness| self.folder_of(*harness, account).is_dir()))
    }

    fn folder_of(&self, harness: Harness, account: &Account) -> PathBuf {
        self.folder.join(harness.to_string()).join(account.to_string())
    }

    /// The account's agent, refused for an account no one added.
    pub fn agent(&self, account: &Account) -> Result<Box<dyn Agent>, Refused> {
        Ok(self.agent_of(self.known(account)?, account))
    }

    fn known(&self, account: &Account) -> Result<Harness, Refused> {
        self.harness_of(account).ok_or(refused!("no account {account} on this machine; add it with `workit login <harness> {account}`"))
    }

    /// The harness's agent, on the account it uses outside workit.
    pub fn own_agent(&self, harness: Harness) -> Box<dyn Agent> {
        self.agent_of(harness, &harness.own_account())
    }

    fn agent_of(&self, harness: Harness, account: &Account) -> Box<dyn Files> {
        let program = self.programs.join(harness.to_string()).display().to_string();
        let is_own = harness.own_account() == *account;
        let home = |own: &str| Home { folder: if is_own { self.user_home.join(own) } else { self.folder_of(harness, account) }, is_own };
        match harness {
            Harness::Claude => Box::new(Claude { program, home: home(".claude") }),
            Harness::Codex => Box::new(Codex { program, home: home(".codex") }),
        }
    }

    /// Makes the account's folder unless it has one, ready for a person to
    /// sign in to. A name is one account's, whichever harness it is of.
    pub fn add(&self, harness: Harness, account: &Account) -> Result<(), Box<dyn Error>> {
        match self.harness_of(account) {
            Some(held) if held != harness => return Err(refused!("{account} is an account of {held}; give this one another name").into()),
            Some(_) => {}
            None => fs::create_dir_all(self.folder_of(harness, account))?,
        }
        let agent = self.agent_of(harness, account);
        self.share_settings(account)?;
        if !agent.is_own() {
            agent.prepare()?;
        }
        Ok(())
    }

    /// Links the account to the settings its harness's accounts share, those
    /// there are.
    pub fn share_settings(&self, account: &Account) -> Result<(), Box<dyn Error>> {
        let harness = self.known(account)?;
        let (own, agent) = (self.agent_of(harness, &harness.own_account()), self.agent_of(harness, account));
        if agent.is_own() {
            return Ok(());
        }
        for shared in own.shared_settings() {
            let (original, link) = (own.home().folder.join(shared), agent.home().folder.join(shared));
            if original.exists() && link.symlink_metadata().is_err() {
                symlink(original, link)?;
            }
        }
        Ok(())
    }

    /// The account's agent on a terminal, refused for one workit runs on
    /// none.
    pub fn terminal_agent(&self, account: &Account) -> Result<Box<dyn TerminalAgent>, Refused> {
        self.agent(account)?.on_terminal().ok_or(refused!("workit cannot show an agent on {account} yet"))
    }

    /// Has the agents a sandbox runs take the repository as one the person
    /// trusts.
    pub fn trust(&self, account: Option<&Account>, repository: &str) -> io::Result<()> {
        let mut on_terminals = self.agents_in_a_sandbox(account).into_iter().filter_map(|agent| (agent as Box<dyn Agent>).on_terminal());
        on_terminals.try_for_each(|agent| agent.trust(repository))
    }

    /// What a sandbox gives the programs in it: each agent its own files.
    pub fn access(&self, account: Option<&Account>) -> Access {
        let agents = self.agents_in_a_sandbox(account);
        Access {
            writes: agents.iter().flat_map(|agent| agent.writes()).collect(),
            environment: agents.iter().flat_map(|agent| agent.environment()).collect(),
        }
    }

    /// The agents that may run in a sandbox: the one on the account, and
    /// those of any other harness on its own; without an account, a person's
    /// shell, each harness's own.
    fn agents_in_a_sandbox(&self, account: Option<&Account>) -> [Box<dyn Files>; Harness::ALL.len()] {
        Harness::ALL.map(|harness| match account {
            Some(account) if self.harness_of(account) == Some(harness) => self.agent_of(harness, account),
            _ => self.agent_of(harness, &harness.own_account()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn accounts(dir: &TempDir) -> Accounts {
        Accounts { user_home: dir.path().join("user_home"), folder: dir.path().join("accounts"), programs: PathBuf::new() }
    }

    fn account(name: &str) -> Account {
        name.parse().unwrap()
    }

    #[test]
    fn an_added_account_shares_the_settings_there_are_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let accounts = accounts(&dir);
        let own = dir.path().join("user_home/.claude");
        fs::create_dir_all(own.join("skills")).unwrap();
        fs::write(own.join("settings.json"), "{}").unwrap();
        fs::write(own.join(".credentials.json"), "").unwrap();

        accounts.add(Harness::Claude, &account("work")).unwrap();
        accounts.add(Harness::Claude, &account("work")).unwrap();

        let folder = dir.path().join("accounts/claude/work");
        let mut held: Vec<_> = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        held.sort();
        assert_eq!(held, [".claude.json", "settings.json", "skills"]);
        assert_eq!(fs::read_link(folder.join("skills")).unwrap(), own.join("skills"));
    }

    #[test]
    fn the_harnesses_own_accounts_are_there_before_any_is_added() {
        let dir = tempfile::tempdir().unwrap();
        let accounts = accounts(&dir);
        accounts.add(Harness::Codex, &account("work")).unwrap();
        accounts.add(Harness::Codex, &account("codex")).unwrap();

        assert_eq!(accounts.all(), [(Harness::Claude, account("claude")), (Harness::Codex, account("codex")), (Harness::Codex, account("work"))]);
        assert_eq!(accounts.agent(&account("work")).unwrap().program(), "codex");
        assert!(accounts.agent(&account("home")).is_err());
    }

    #[test]
    fn a_name_is_one_account_whichever_harness_it_is_of() {
        let dir = tempfile::tempdir().unwrap();
        let accounts = accounts(&dir);
        accounts.add(Harness::Claude, &account("work")).unwrap();

        for taken in ["work", "claude"] {
            assert!(accounts.add(Harness::Codex, &account(taken)).is_err(), "{taken}");
        }
        assert_eq!(accounts.all().len(), 3);
    }

    #[test]
    fn a_sandbox_opens_only_the_agents_own_account_of_its_harness() {
        let dir = tempfile::tempdir().unwrap();
        let (accounts, user_home) = (accounts(&dir), dir.path().join("user_home"));
        accounts.add(Harness::Claude, &account("work")).unwrap();
        let work = dir.path().join("accounts/claude/work");

        let access = accounts.access(Some(&account("work")));
        assert_eq!(access.writes, [work.clone(), user_home.join(".codex")]);
        assert!(access.environment.contains(&("CLAUDE_CONFIG_DIR", Some(work.display().to_string()))));
        assert!(access.environment.contains(&("CODEX_HOME", None)));

        let access = accounts.access(None);
        assert_eq!(access.writes, [user_home.join(".claude"), user_home.join(".claude.json"), user_home.join(".codex")]);
        assert!(access.environment.contains(&("CLAUDE_CONFIG_DIR", None)), "one the server was started with does not reach it");
    }
}
