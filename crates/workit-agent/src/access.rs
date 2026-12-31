//! What a sandbox gives the agent programs in it.

use std::io;
use std::path::PathBuf;

use crate::Account;

/// The accounts a sandbox's programs use, one of each harness.
pub struct Access(pub(crate) Vec<Account>);

impl Access {
    /// Makes the accounts ready for work in the repository, which the person
    /// trusts.
    pub fn prepare(&self, repository: &str) -> io::Result<()> {
        let shared = self.0.iter().try_for_each(Account::share_settings);
        let trusted = self.0.iter().try_for_each(|account| account.harness.adapter().trust(&account.home, repository));
        shared.and(trusted)
    }

    /// The files the programs keep, so conversations can resume.
    pub fn writes(&self) -> Vec<PathBuf> {
        self.0.iter().flat_map(|account| account.harness.adapter().writes(&account.home)).collect()
    }

    /// The variables they need, each set or taken away.
    pub fn environment(&self) -> Vec<(&'static str, Option<String>)> {
        self.0.iter().flat_map(Account::environment).collect()
    }
}
