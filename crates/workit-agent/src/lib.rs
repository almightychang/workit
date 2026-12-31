//! Agents, run through the harness of their account: how to sign in to it,
//! how to run its program, and how to exchange messages with it. Nothing
//! outside this crate goes by which harness it is, but the usage limits,
//! read for Claude alone.

mod account;
mod accounts;
mod claude;
mod codex;
mod connection;
mod harness;
mod reach;
mod roster;

use std::io;
use std::path::PathBuf;
use std::process::Output;

pub use account::Account;
pub use accounts::Accounts;
pub use connection::{Cause, Connection, Connector, Event, Outcome, Progress};
pub use harness::Harness;
pub use reach::Access;
use account::Home;
use reach::Reach;
use workit_core::{Refused, SessionId};

/// An agent, to run on its account with its conversation.
pub trait Agent {
    /// Makes its account ready for work in the repository, which the person
    /// trusts.
    fn prepare(&self, repository: &str) -> io::Result<()>;

    /// What its sandbox is to give it.
    fn access(&self) -> Access;

    /// The words that run it for a person to watch and type to, refused
    /// where workit cannot show it.
    fn interactive_command(&self, opening: &Opening) -> Result<Vec<String>, Refused>;

    /// What runs it with no screen, for workit to exchange messages with.
    /// Its commits are written to `git`: a worktree's own git folder, and the
    /// repository's.
    fn connector(&self, opening: &Opening, git: &[&str]) -> Connector;
}

/// How an agent's conversation opens: it goes on where it was, or begins if
/// the program never saved it.
pub struct Opening<'a> {
    /// The folder it works in.
    pub folder: &'a str,
    /// What the agent is told about workit.
    pub guide: &'a str,
    /// What it reads before anything else.
    pub first: Option<&'a str>,
    /// What it reads if it begins and is given no `first`.
    pub greeting: Option<&'a str>,
}

impl<'a> Opening<'a> {
    fn first(&self, resumed: bool) -> Option<&'a str> {
        self.first.or(self.greeting.filter(|_| !resumed))
    }
}

/// What workit knows of a harness's program, and how it keeps an account's
/// files.
trait Program {
    fn install_hint(&self) -> &'static str;

    /// Its own home, in the person's.
    fn own_folder(&self) -> &'static str;

    /// The variable that names the program its home, when that is not its
    /// own.
    fn home_variable(&self) -> &'static str;

    /// The variables it is run with besides its home's, and their values.
    fn variables(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// What of its own home every account shares: how a person set the
    /// program up, and nothing of sign-ins or conversations.
    fn shared_settings(&self) -> &'static [&'static str];

    /// The arguments that sign a person in.
    fn login(&self) -> &'static [&'static str];

    /// The arguments that ask who is signed in, and what the answer says.
    fn login_status(&self) -> &'static [&'static str];
    fn who(&self, answer: Output) -> io::Result<Option<String>>;

    /// What the program keeps, all of it to write.
    fn writes(&self, home: &Home) -> Vec<PathBuf> {
        vec![home.folder.clone()]
    }

    /// Makes a new account's files ready, so the program's first run on it
    /// goes straight to the conversation.
    fn prepare(&self, _: &Home) -> io::Result<()> {
        Ok(())
    }

    /// Has the program take the repository as one the person trusts, so
    /// its agents are not asked.
    fn trust(&self, _: &Home, _repository: &str) -> io::Result<()> {
        Ok(())
    }

    fn agent(&self, account: Account, session: SessionId, reach: Reach) -> Box<dyn Agent>;
}
