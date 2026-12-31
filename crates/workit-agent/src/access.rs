use std::io;
use std::path::PathBuf;

use crate::Account;

pub struct Access(pub(crate) Vec<Account>);

impl Access {
    pub fn prepare(&self, repository: &str) -> io::Result<()> {
        let shared = self.0.iter().try_for_each(Account::share_settings);
        let trusted = self.0.iter().try_for_each(|account| account.harness.adapter().trust(&account.home, repository));
        shared.and(trusted)
    }

    pub fn writes(&self) -> Vec<PathBuf> {
        self.0.iter().flat_map(|account| account.harness.adapter().writes(&account.home)).collect()
    }

    pub fn environment(&self) -> Vec<(&'static str, Option<String>)> {
        self.0.iter().flat_map(Account::environment).collect()
    }
}
