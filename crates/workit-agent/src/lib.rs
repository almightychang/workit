//! The harnesses workit runs agents in, and all it knows of each: where
//! an account of it keeps its files, how to sign in, and how to run
//! it. Nothing outside this crate goes by which harness it is, but the usage
//! limits, read for Claude alone.

mod accounts;
mod claude;
mod codex;
mod connection;
mod harness;

use std::io;
use std::path::PathBuf;
use std::process::Command;

pub use accounts::Accounts;
pub use connection::{Cause, Connection, Connector, Event, Outcome, Progress};
pub use harness::Harness;
use workit_core::SessionId;

/// An agent, used through its harness on one account.
pub trait Agent {
    fn program(&self) -> &str;

    /// How a person installs the program.
    fn install_hint(&self) -> &'static str;

    /// Whether its account is the one its harness uses outside workit.
    fn is_own(&self) -> bool;

    /// Signs a person in, as the harness has them do it.
    fn login(&self) -> Command;

    /// Who is signed in, asked of the program; none if no one is.
    fn signed_in(&self) -> io::Result<Option<String>>;

    /// The agent on a terminal, if workit runs it on one.
    fn on_terminal(self: Box<Self>) -> Option<Box<dyn TerminalAgent>>;

    /// What opens the conversation without a terminal, in `folder`, whose
    /// commits are written to `git`: a worktree's own git folder, and the
    /// repository's.
    fn connector(&self, opening: &Opening, folder: &str, git: &[&str]) -> Connector;
}

/// How a harness keeps an account's files.
pub(crate) trait Files: Agent {
    fn home(&self) -> &Home;

    /// The variable that names the program its home, when that is not its
    /// own.
    fn home_variable(&self) -> &'static str;

    /// What of its own home every account shares: how a person set the
    /// program up, and nothing of who signed in or what was said.
    fn shared_settings(&self) -> &'static [&'static str];

    /// What the program keeps, all of it to write.
    fn writes(&self) -> Vec<PathBuf> {
        vec![self.home().folder.clone()]
    }

    /// The variables it is run with besides its home's, and their values.
    fn variables(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// Makes a new account's files ready, so the program's first run on it
    /// goes straight to the conversation.
    fn prepare(&self) -> io::Result<()> {
        Ok(())
    }

    /// The variables a run on this account needs, each set or taken away.
    fn environment(&self) -> Vec<(&'static str, Option<String>)> {
        let home = self.home();
        let named = (!home.is_own).then(|| home.folder.display().to_string());
        let variables = self.variables().iter().map(|&(variable, value)| (variable, Some(value.to_owned())));
        [(self.home_variable(), named)].into_iter().chain(variables).collect()
    }

    /// The program with these arguments, run on this account.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.program());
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

/// Where an account's sign-in and conversations are kept: a folder the
/// program is told of, or its own, which it finds by itself.
pub(crate) struct Home {
    pub folder: PathBuf,
    pub is_own: bool,
}

/// An agent that draws its conversation on a terminal.
pub trait TerminalAgent {
    /// The words that run the program on the conversation.
    fn command_line(&self, opening: &Opening) -> Vec<String>;

    /// Has the program take the repository as one the person trusts, so
    /// its agents are not asked.
    fn trust(&self, repository: &str) -> io::Result<()>;

    /// Whether the program saved the conversation it held in `workspace`.
    fn has_conversation(&self, workspace: &str, session: &SessionId) -> bool;
}

/// A conversation an agent program opens.
pub struct Opening<'a> {
    /// A new one's id, which a program that makes up its own does not take.
    pub session: &'a SessionId,
    /// The program saved it before, and goes on with it.
    pub resumed: bool,
    /// What the agent is told about workit.
    pub guide: &'a str,
    /// What the agent reads before anything else.
    pub first: Option<&'a str>,
}

/// What a sandbox gives the agent programs in it: the files they keep, so
/// conversations can resume, and the variables they need, each set or taken
/// away.
#[derive(Default)]
pub struct Access {
    pub writes: Vec<PathBuf>,
    pub environment: Vec<(&'static str, Option<String>)>,
}
