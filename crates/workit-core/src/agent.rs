//! An agent: one conversation, on one account. It is there whether it runs
//! or not, and knows nothing of where it runs or what for.

use crate::{AccountName, Refused, SessionId, refused};

/// Its account is its for good: a harness keeps the conversation with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub account: AccountName,
    /// The conversation it goes on with.
    pub session: SessionId,
    pub is_running: bool,
}

impl Agent {
    /// Runs it again, on the account asked for if it is the one it is on.
    pub(crate) fn resume(&mut self, account: Option<AccountName>) -> Result<(), Refused> {
        if self.is_running {
            return Err(refused!("the agent is already running"));
        }
        if account.is_some_and(|account| account != self.account) {
            return Err(refused!("the agent is on {}, where its conversation is kept", self.account));
        }
        self.is_running = true;
        Ok(())
    }
}
