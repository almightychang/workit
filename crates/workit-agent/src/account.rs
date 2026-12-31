use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use workit_core::AccountName;

use crate::{Harness, Limit};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: AccountName,
    pub harness: Harness,
    pub program: String,
    pub(crate) home: Home,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Home {
    Own(PathBuf),
    Added { folder: PathBuf, settings_from: PathBuf },
}

impl Home {
    pub fn folder(&self) -> &Path {
        match self {
            Home::Own(folder) | Home::Added { folder, .. } => folder,
        }
    }
}

impl Account {
    pub fn install_hint(&self) -> &'static str {
        self.harness.adapter().install_hint()
    }

    pub fn is_own(&self) -> bool {
        matches!(self.home, Home::Own(_))
    }

    pub fn login(&self) -> Command {
        self.command(self.harness.adapter().login())
    }

    pub fn identity(&self) -> io::Result<Option<String>> {
        self.harness.adapter().identity(self)
    }

    pub fn limits(&self) -> io::Result<Option<Vec<Limit>>> {
        match self.harness.adapter().limits(self) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            answer => answer,
        }
    }

    pub(crate) fn share_settings(&self) -> io::Result<()> {
        let Home::Added { folder, settings_from } = &self.home else { return Ok(()) };
        for shared in self.harness.adapter().shared_settings() {
            let (original, link) = (settings_from.join(shared), folder.join(shared));
            if original.exists() && link.symlink_metadata().is_err() {
                symlink(original, link)?;
            }
        }
        Ok(())
    }

    pub(crate) fn environment(&self) -> Vec<(&'static str, Option<String>)> {
        let adapter = self.harness.adapter();
        let named = (!self.is_own()).then(|| self.home.folder().display().to_string());
        let variables = adapter.variables().iter().map(|&(variable, value)| (variable, Some(value.to_owned())));
        [(adapter.home_variable(), named)].into_iter().chain(variables).collect()
    }

    pub(crate) fn command(&self, args: &[&str]) -> Command {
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
