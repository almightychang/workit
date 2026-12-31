//! Where the accounts on this machine are kept. Whatever asks reads them
//! anew, since a person may sign in to another at any time.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

use workit_core::{self as core, AccountName, Refused};

use crate::account::Home;
use crate::reach::Reach;
use crate::roster::Roster;
use crate::{Access, Account, Agent, Harness};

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
    pub fn all(&self) -> Vec<Account> {
        self.read().all()
    }

    /// The account of that name, refused if no one added it.
    pub fn find(&self, name: &AccountName) -> Result<Account, Refused> {
        self.read().find(name).cloned()
    }

    /// The account the harness uses outside workit.
    pub fn own(&self, harness: Harness) -> Account {
        let home = Home { folder: self.user_home.join(harness.program().own_folder()), is_own: true };
        self.account(harness, harness.own_account(), home)
    }

    /// Makes the account's folder unless it has one, ready for a person to
    /// sign in to.
    pub fn add(&self, harness: Harness, name: &AccountName) -> Result<(), Box<dyn Error>> {
        self.read().check_free(harness, name)?;
        if *name == harness.own_account() {
            return Ok(());
        }
        let account = self.added(harness, name.clone());
        fs::create_dir_all(&account.home.folder)?;
        harness.program().prepare(&account.home)?;
        Reach { accounts: vec![account], own: vec![self.own(harness)] }.share_settings()?;
        Ok(())
    }

    /// The agent of the record, to run on its account; refused if that is
    /// gone.
    pub fn agent(&self, record: &core::Agent) -> Result<Box<dyn Agent>, Refused> {
        let roster = self.read();
        let account = roster.find(&record.account)?;
        let reach = self.reach(&roster, Some(account));
        Ok(account.harness.program().agent(account.clone(), record.session.clone(), reach))
    }

    /// Makes the harnesses' own accounts ready for a person's shell, where
    /// they may run any of the programs.
    pub fn prepare_shell(&self, repository: &str) -> std::io::Result<()> {
        self.reach(&self.read(), None).prepare(repository)
    }

    pub fn shell_access(&self) -> Access {
        self.reach(&self.read(), None).access()
    }

    fn reach(&self, roster: &Roster, chosen: Option<&Account>) -> Reach {
        Reach { accounts: roster.in_a_sandbox(chosen), own: Harness::ALL.map(|harness| self.own(harness)).into() }
    }

    fn read(&self) -> Roster {
        let added = Harness::ALL.into_iter().flat_map(|harness| {
            let entries = fs::read_dir(self.folder.join(harness.to_string())).into_iter().flatten().flatten();
            let folders = entries.filter(|entry| entry.path().is_dir());
            folders.filter_map(move |folder| Some(self.added(harness, folder.file_name().to_str()?.parse().ok()?)))
        });
        Roster::new(Harness::ALL.map(|harness| self.own(harness)), added.collect())
    }

    /// The account of that name a person added to the harness, or is to.
    fn added(&self, harness: Harness, name: AccountName) -> Account {
        let folder = self.folder.join(harness.to_string()).join(name.to_string());
        self.account(harness, name, Home { folder, is_own: false })
    }

    fn account(&self, harness: Harness, name: AccountName, home: Home) -> Account {
        Account { name, harness, program: self.programs.join(harness.to_string()).display().to_string(), home }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn accounts(dir: &TempDir) -> Accounts {
        Accounts { user_home: dir.path().join("user_home"), folder: dir.path().join("accounts"), programs: PathBuf::new() }
    }

    fn account(name: &str) -> AccountName {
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

        assert_eq!(accounts.all().into_iter().map(|account| account.name).collect::<Vec<_>>(), ["claude", "codex", "work"].map(account));
        assert_eq!(accounts.find(&account("work")).unwrap().program, "codex");
    }

    #[test]
    fn an_account_is_not_added_under_a_name_another_harness_has() {
        let dir = tempfile::tempdir().unwrap();
        let accounts = accounts(&dir);
        accounts.add(Harness::Claude, &account("work")).unwrap();
        assert!(accounts.add(Harness::Codex, &account("work")).is_err());
        assert!(!dir.path().join("accounts/codex/work").exists());
    }

    #[test]
    fn a_sandbox_opens_only_the_agents_own_account_of_its_harness() {
        let dir = tempfile::tempdir().unwrap();
        let (accounts, user_home) = (accounts(&dir), dir.path().join("user_home"));
        accounts.add(Harness::Claude, &account("work")).unwrap();
        let work = dir.path().join("accounts/claude/work");

        let record = core::Agent { account: account("work"), session: core::SessionId::new(), is_running: true };
        let access = accounts.agent(&record).unwrap().access();
        assert_eq!(access.writes, [work.clone(), user_home.join(".codex")]);
        assert!(access.environment.contains(&("CLAUDE_CONFIG_DIR", Some(work.display().to_string()))));
        assert!(access.environment.contains(&("CODEX_HOME", None)));

        let access = accounts.shell_access();
        assert_eq!(access.writes, [user_home.join(".claude"), user_home.join(".claude.json"), user_home.join(".codex")]);
        assert!(access.environment.contains(&("CLAUDE_CONFIG_DIR", None)), "one the server was started with does not reach it");
    }
}
