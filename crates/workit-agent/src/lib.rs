mod access;
mod account;
mod accounts;
mod claude;
mod codex;
mod connection;
mod exchange;
mod harness;
mod limit;
mod store;

use std::io;
use std::path::PathBuf;

pub use access::Access;
pub use account::Account;
pub use accounts::Accounts;
pub use connection::{Cause, Connection, Connector, Event, Outcome, Progress};
pub use harness::Harness;
pub use limit::Limit;
pub use store::AccountStore;
use account::Home;
use workit_core::{Refused, SessionId};

pub trait Agent {
    fn interactive_command(&self, opening: &Opening) -> Result<Vec<String>, Refused>;

    fn connector(&self, opening: &Opening, git_folders: &[&str]) -> Connector;
}

pub struct Opening<'a> {
    pub folder: &'a str,
    pub guide: &'a str,
    pub message: Option<&'a str>,
    pub greeting: Option<&'a str>,
}

impl<'a> Opening<'a> {
    fn first_message(&self, resumed: bool) -> Option<&'a str> {
        self.message.or(self.greeting.filter(|_| !resumed))
    }
}

trait Adapter {
    fn install_hint(&self) -> &'static str;

    fn own_folder(&self) -> &'static str;

    fn home_variable(&self) -> &'static str;

    fn variables(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    fn shared_settings(&self) -> &'static [&'static str];

    fn login(&self) -> &'static [&'static str];

    fn identity(&self, account: &Account) -> io::Result<Option<String>>;

    fn limits(&self, account: &Account) -> io::Result<Option<Vec<Limit>>>;

    fn writes(&self, home: &Home) -> Vec<PathBuf> {
        vec![home.folder().to_owned()]
    }

    fn skip_onboarding(&self, _: &Home) -> io::Result<()> {
        Ok(())
    }

    fn trust(&self, _: &Home, _repository: &str) -> io::Result<()> {
        Ok(())
    }

    fn agent(&self, account: Account, session: SessionId) -> Box<dyn Agent>;
}
