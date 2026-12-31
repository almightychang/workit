//! Signing in to accounts, and who is signed in to each. A person signs in
//! to the harness itself, here on their terminal; workit takes no
//! part in it and sees no credential.

use std::error::Error;
use std::fmt::Write as _;
use std::io::Write;
use std::{env, thread};

use workit_agent::{Account, AccountStore, Harness};
use workit_core::AccountName;

use crate::BIN;

/// Has the account's program sign a person in, the account added to the
/// harness if one is given.
pub fn login(store: &AccountStore, harness: Option<Harness>, name: &AccountName, out: &mut Vec<u8>) -> Result<(), Box<dyn Error>> {
    if env::var_os("WORKIT_SANDBOX").is_some() {
        return Err("sign in from outside the sandbox, which cannot add an account".into());
    }
    if let Some(harness) = harness {
        store.add(harness, name)?;
    }
    let account = store.read().find(name)?.clone();
    let signed = account.login().status().map_err(|error| format!("{}: {error}; {}", account.program, account.install_hint()))?;
    if !signed.success() {
        return Err(format!("{} did not sign in to {name}", account.program).into());
    }
    writeln!(out, "{}", line(&account))?;
    Ok(())
}

/// Who is signed in to each account of the programs installed here, a line
/// each. Every program is asked at once, since each takes a while to start.
pub fn report(store: &AccountStore) -> String {
    let accounts = store.read();
    let all = accounts.all();
    let lines = thread::scope(|scope| {
        let asked: Vec<_> = all.iter().map(|account| scope.spawn(move || line(account))).collect();
        asked.into_iter().map(|line| line.join().expect("asking who is signed in does not panic")).collect::<Vec<_>>()
    });
    lines.iter().fold(String::new(), |mut report, line| {
        let _ = writeln!(report, "{line}");
        report
    })
}

fn line(account: &Account) -> String {
    let name = &account.name;
    let named = if account.is_own() { name.to_string() } else { format!("{name} ({})", account.program) };
    match account.signed_in() {
        Ok(Some(who)) => format!("✓ {named} — {who}"),
        Ok(None) => format!("✗ {named} — sign in with `{BIN} login {name}`"),
        Err(error) => format!("✗ {named} — {error}; {}", account.install_hint()),
    }
}
