//! What the programs in a sandbox reach of the accounts they use.

use std::io;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use crate::Account;

/// What a sandbox gives the agent programs in it: the files they keep, so
/// conversations can resume, and the variables they need, each set or taken
/// away.
pub struct Access {
    pub writes: Vec<PathBuf>,
    pub environment: Vec<(&'static str, Option<String>)>,
}

/// The accounts a sandbox's programs use, one of each harness, and each
/// harness's own, whose settings the others share.
pub(crate) struct Reach {
    pub accounts: Vec<Account>,
    pub own: Vec<Account>,
}

impl Reach {
    pub fn access(&self) -> Access {
        Access {
            writes: self.accounts.iter().flat_map(|account| account.harness.program().writes(&account.home)).collect(),
            environment: self.accounts.iter().flat_map(Account::environment).collect(),
        }
    }

    /// Makes the accounts ready for work in the repository, which the person
    /// trusts.
    pub fn prepare(&self, repository: &str) -> io::Result<()> {
        let shared = self.share_settings();
        let trusted = self.accounts.iter().try_for_each(|account| account.harness.program().trust(&account.home, repository));
        shared.and(trusted)
    }

    /// Links each account to the settings its harness's accounts share, those
    /// there are.
    pub fn share_settings(&self) -> io::Result<()> {
        for account in self.accounts.iter().filter(|account| !account.is_own()) {
            for own in self.own.iter().filter(|own| own.harness == account.harness) {
                for shared in account.harness.program().shared_settings() {
                    let (original, link) = (own.home.folder.join(shared), account.home.folder.join(shared));
                    if original.exists() && link.symlink_metadata().is_err() {
                        symlink(original, link)?;
                    }
                }
            }
        }
        Ok(())
    }
}
