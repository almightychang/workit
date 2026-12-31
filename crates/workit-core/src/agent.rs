use crate::{AccountName, Refused, SessionId, refused};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub account: AccountName,
    pub session: SessionId,
    pub is_running: bool,
}

impl Agent {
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
