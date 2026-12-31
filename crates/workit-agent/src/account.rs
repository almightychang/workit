//! An account: a harness's program, signed in to by a person. Its sign-in and
//! conversations are kept in a folder of its own.

use std::io;
use std::path::PathBuf;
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

/// Where an account's sign-in and conversations are kept: a folder the
/// program is told of, or its own, which it finds by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Home {
    pub folder: PathBuf,
    pub is_own: bool,
}

impl Account {
    /// How a person installs the program.
    pub fn install_hint(&self) -> &'static str {
        self.harness.program().install_hint()
    }

    /// Whether it is the one its harness uses outside workit.
    pub fn is_own(&self) -> bool {
        self.home.is_own
    }

    /// Signs a person in, as the harness has them do it.
    pub fn login(&self) -> Command {
        self.command(self.harness.program().login())
    }

    /// Who is signed in, asked of the program; none if no one is.
    pub fn signed_in(&self) -> io::Result<Option<String>> {
        let program = self.harness.program();
        program.who(self.command(program.login_status()).output()?)
    }

    /// The variables a run on this account needs, each set or taken away.
    pub(crate) fn environment(&self) -> Vec<(&'static str, Option<String>)> {
        let program = self.harness.program();
        let named = (!self.home.is_own).then(|| self.home.folder.display().to_string());
        let variables = program.variables().iter().map(|&(variable, value)| (variable, Some(value.to_owned())));
        [(program.home_variable(), named)].into_iter().chain(variables).collect()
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
