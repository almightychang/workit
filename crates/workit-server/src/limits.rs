use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use workit_agent::{Account, AccountStore, Limit};
use workit_core::AccountName;

const EVERY: Duration = Duration::from_secs(5 * 60);

pub type AccountLimits = (AccountName, Option<Vec<Limit>>);

#[derive(Default)]
pub struct Limits {
    asked_at: Option<Instant>,
    known: Arc<Mutex<Vec<AccountLimits>>>,
}

impl Limits {
    pub fn read(&mut self, store: &AccountStore) -> Vec<AccountLimits> {
        if self.asked_at.is_none_or(|at| at.elapsed() >= EVERY) {
            self.asked_at = Some(Instant::now());
            let (accounts, known) = (store.read(), Arc::clone(&self.known));
            thread::spawn(move || {
                let answers = ask(&accounts.all());
                *known.lock().expect("no one panics holding the limits") = answers;
            });
        }
        self.known.lock().expect("no one panics holding the limits").clone()
    }
}

fn ask(accounts: &[&Account]) -> Vec<AccountLimits> {
    thread::scope(|scope| {
        let asked: Vec<_> = accounts.iter().map(|account| scope.spawn(|| limits(account))).collect();
        asked.into_iter().filter_map(|answer| answer.join().expect("asking an account's limits does not panic")).collect()
    })
}

fn limits(account: &Account) -> Option<AccountLimits> {
    let known = match account.limits() {
        Ok(limits) => Some(limits?),
        Err(why) => {
            crate::log!("reading the limits of {}: {why}", account.name);
            None
        }
    };
    Some((account.name.clone(), known))
}
