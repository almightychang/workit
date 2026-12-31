//! Where the accounts on this machine are kept.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

use workit_core::AccountName;

use crate::account::Home;
use crate::{Account, Accounts, Harness};

pub struct AccountStore {
    /// The home directory, holding each harness's own.
    pub user_home: PathBuf,
    /// Holds a folder for every other account, as `<harness>/<name>`.
    pub folder: PathBuf,
    /// Holds the programs; empty, they are found on the PATH.
    pub programs: PathBuf,
}

impl AccountStore {
    /// The accounts there are now: a person may add another at any time.
    pub fn read(&self) -> Accounts {
        let added = Harness::ALL.into_iter().flat_map(|harness| {
            let entries = fs::read_dir(self.folder.join(harness.to_string())).into_iter().flatten().flatten();
            let folders = entries.filter(|entry| entry.path().is_dir());
            folders.filter_map(move |folder| Some(self.added(harness, folder.file_name().to_str()?.parse().ok()?)))
        });
        let own = Harness::ALL.map(|harness| self.account(harness, harness.own_account(), Home::Own(self.own_folder(harness))));
        Accounts::new(own, added.collect())
    }

    /// Makes the account's folder unless it has one, ready for a person to
    /// sign in to.
    pub fn add(&self, harness: Harness, name: &AccountName) -> Result<(), Box<dyn Error>> {
        self.read().check_free(harness, name)?;
        if *name == harness.own_account() {
            return Ok(());
        }
        let account = self.added(harness, name.clone());
        fs::create_dir_all(account.home.folder())?;
        harness.adapter().prepare(&account.home)?;
        account.share_settings()?;
        Ok(())
    }

    /// The account of that name a person added to the harness, or is to.
    fn added(&self, harness: Harness, name: AccountName) -> Account {
        let folder = self.folder.join(harness.to_string()).join(name.to_string());
        self.account(harness, name, Home::Added { folder, own: self.own_folder(harness) })
    }

    fn own_folder(&self, harness: Harness) -> PathBuf {
        self.user_home.join(harness.adapter().own_folder())
    }

    fn account(&self, harness: Harness, name: AccountName, home: Home) -> Account {
        Account { name, harness, program: self.programs.join(harness.to_string()).display().to_string(), home }
    }
}

#[cfg(test)]
mod tests {
    use workit_core::{Agent, SessionId};

    use super::*;
    use tempfile::TempDir;

    fn store(dir: &TempDir) -> AccountStore {
        AccountStore { user_home: dir.path().join("user_home"), folder: dir.path().join("accounts"), programs: PathBuf::new() }
    }

    fn account(name: &str) -> AccountName {
        name.parse().unwrap()
    }

    #[test]
    fn an_added_account_shares_the_settings_there_are_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let own = dir.path().join("user_home/.claude");
        fs::create_dir_all(own.join("skills")).unwrap();
        fs::write(own.join("settings.json"), "{}").unwrap();
        fs::write(own.join(".credentials.json"), "").unwrap();

        store.add(Harness::Claude, &account("work")).unwrap();
        store.add(Harness::Claude, &account("work")).unwrap();

        let folder = dir.path().join("accounts/claude/work");
        let mut held: Vec<_> = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        held.sort();
        assert_eq!(held, [".claude.json", "settings.json", "skills"]);
        assert_eq!(fs::read_link(folder.join("skills")).unwrap(), own.join("skills"));
    }

    #[test]
    fn the_harnesses_own_accounts_are_there_before_any_is_added() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        store.add(Harness::Codex, &account("work")).unwrap();
        store.add(Harness::Codex, &account("codex")).unwrap();

        let accounts = store.read();
        assert_eq!(accounts.all().into_iter().map(|account| account.name.clone()).collect::<Vec<_>>(), ["claude", "codex", "work"].map(account));
        assert_eq!(accounts.find(&account("work")).unwrap().program, "codex");
    }

    #[test]
    fn an_account_is_not_added_under_a_name_another_harness_has() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        store.add(Harness::Claude, &account("work")).unwrap();
        assert!(store.add(Harness::Codex, &account("work")).is_err());
        assert!(!dir.path().join("accounts/codex/work").exists());
    }

    #[test]
    fn a_sandbox_opens_only_the_agents_own_account_of_its_harness() {
        let dir = tempfile::tempdir().unwrap();
        let (store, user_home) = (store(&dir), dir.path().join("user_home"));
        store.add(Harness::Claude, &account("work")).unwrap();
        let work = dir.path().join("accounts/claude/work");

        let accounts = store.read();
        let record = Agent { account: account("work"), session: SessionId::new(), is_running: true };
        let access = accounts.access(Some(&record)).unwrap();
        assert_eq!(access.writes(), [work.clone(), user_home.join(".codex")]);
        assert!(access.environment().contains(&("CLAUDE_CONFIG_DIR", Some(work.display().to_string()))));
        assert!(access.environment().contains(&("CODEX_HOME", None)));

        let access = accounts.access(None).unwrap();
        assert_eq!(access.writes(), [user_home.join(".claude"), user_home.join(".claude.json"), user_home.join(".codex")]);
        assert!(access.environment().contains(&("CLAUDE_CONFIG_DIR", None)), "one the server was started with does not reach it");
    }
}
