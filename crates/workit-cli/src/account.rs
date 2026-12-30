//! Signing in to accounts, and who is signed in to each. A person signs in
//! to the harness itself, here on their terminal; workit takes no
//! part in it and sees no credential.

use std::error::Error;
use std::fmt::Write as _;
use std::io::Write;
use std::{env, thread};

use workit_agent::{Accounts, Agent, Harness};
use workit_core::Account;

use crate::BIN;

/// Has the account's program sign a person in, the account added to the
/// harness if one is given.
pub fn login(accounts: &Accounts, harness: Option<Harness>, account: &Account, out: &mut Vec<u8>) -> Result<(), Box<dyn Error>> {
    if env::var_os("WORKIT_SANDBOX").is_some() {
        return Err("sign in from outside the sandbox, which cannot add an account".into());
    }
    if let Some(harness) = harness {
        accounts.add(harness, account)?;
    }
    let agent = accounts.agent(account)?;
    let signed = agent.login().status().map_err(|error| format!("{}: {error}; {}", agent.program(), agent.install_hint()))?;
    if !signed.success() {
        return Err(format!("{} did not sign in to {account}", agent.program()).into());
    }
    writeln!(out, "{}", line(account, agent.as_ref()))?;
    Ok(())
}

/// Who is signed in to each account of the programs installed here, a line
/// each. Every program is asked at once, since each takes a while to start.
pub fn report(accounts: &Accounts) -> String {
    let all = accounts.all();
    let lines = thread::scope(|scope| {
        let asked: Vec<_> = all.iter().map(|(_, account)| scope.spawn(move || accounts.agent(account).map(|agent| line(account, agent.as_ref())).ok())).collect();
        asked.into_iter().filter_map(|line| line.join().expect("asking who is signed in does not panic")).collect::<Vec<_>>()
    });
    lines.iter().fold(String::new(), |mut report, line| {
        let _ = writeln!(report, "{line}");
        report
    })
}

fn line(account: &Account, agent: &dyn Agent) -> String {
    let named = if agent.is_own() { account.to_string() } else { format!("{account} ({})", agent.program()) };
    match agent.signed_in() {
        Ok(Some(who)) => format!("✓ {named} — {who}"),
        Ok(None) => format!("✗ {named} — sign in with `{BIN} login {account}`"),
        Err(error) => format!("✗ {named} — {error}; {}", agent.install_hint()),
    }
}
