use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::AccountName;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountLimits {
    pub account: AccountName,
    pub limits: Option<Vec<Limit>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    pub name: String,
    pub used: u16,
    pub resets: Option<Timestamp>,
}

impl AccountLimits {
    pub fn current(&self, now: Timestamp) -> AccountLimits {
        let current = |limits: &Vec<Limit>| limits.iter().filter(|limit| limit.resets.is_none_or(|resets| resets > now)).cloned().collect();
        AccountLimits { account: self.account.clone(), limits: self.limits.as_ref().map(current) }
    }
}

impl Limit {
    pub fn new(of: Option<&str>, span: &str, percent: f64, resets: Option<Timestamp>) -> Limit {
        let name = of.map_or_else(|| span.to_owned(), |of| format!("{of} {span}"));
        Limit { name, used: percent.round().clamp(0.0, f64::from(u16::MAX)) as u16, resets }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_that_reset_since_it_was_read_is_left_out() {
        let at = |seconds| Timestamp::from_second(seconds).unwrap();
        let limit = |resets| Limit::new(None, "5h", 40.0, resets);
        let known = |limits| AccountLimits { account: "claude".parse().unwrap(), limits };
        let read = known(Some(vec![limit(Some(at(10))), limit(Some(at(11))), limit(None)]));
        assert_eq!(read.current(at(10)), known(Some(vec![limit(Some(at(11))), limit(None)])));
        assert_eq!(known(None).current(at(10)), known(None));
    }
}
