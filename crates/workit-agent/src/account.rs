//! An account: a harness's program, signed in to by a person. Its sign-in and
//! conversations are kept in a folder of its own.

use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use workit_core::AccountName;

use crate::Harness;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: AccountName,
    pub harness: Harness,
    /// The program, as it is run.
    pub program: String,
    pub(crate) home: Home,
}

/// Where an account's sign-in and conversations are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Home {
    /// The program's own folder, which it finds by itself.
    Own(PathBuf),
    /// A folder the program is given, and the program's own, whose settings
    /// it shares.
    Added { folder: PathBuf, own: PathBuf },
}

impl Home {
    pub fn folder(&self) -> &Path {
        match self {
            Home::Own(folder) | Home::Added { folder, .. } => folder,
        }
    }
}

impl Account {
    /// How a person installs the program.
    pub fn install_hint(&self) -> &'static str {
        self.harness.adapter().install_hint()
    }

    /// Whether it is the one its harness uses outside workit.
    pub fn is_own(&self) -> bool {
        matches!(self.home, Home::Own(_))
    }

    /// Signs a person in, as the harness has them do it.
    pub fn login(&self) -> Command {
        self.command(self.harness.adapter().login())
    }

    /// Who is signed in, asked of the program; none if no one is.
    pub fn signed_in(&self) -> io::Result<Option<String>> {
        let adapter = self.harness.adapter();
        adapter.who(self.command(adapter.login_status()).output()?)
    }

    /// Links it to the settings its harness's accounts share, those there
    /// are.
    pub(crate) fn share_settings(&self) -> io::Result<()> {
        let Home::Added { folder, own } = &self.home else { return Ok(()) };
        for shared in self.harness.adapter().shared_settings() {
            let (original, link) = (own.join(shared), folder.join(shared));
            if original.exists() && link.symlink_metadata().is_err() {
                symlink(original, link)?;
            }
        }
        Ok(())
    }

    /// The variables a run on this account needs, each set or taken away.
    pub(crate) fn environment(&self) -> Vec<(&'static str, Option<String>)> {
        let adapter = self.harness.adapter();
        let named = (!self.is_own()).then(|| self.home.folder().display().to_string());
        let variables = adapter.variables().iter().map(|&(variable, value)| (variable, Some(value.to_owned())));
        [(adapter.home_variable(), named)].into_iter().chain(variables).collect()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command.args(args);
        for (variable, value) in self.environment() {
            match value {
                Some(value) => command.env(variable, value),
                None => command.env_remove(variable),
            };
        }
        command
    }
}
