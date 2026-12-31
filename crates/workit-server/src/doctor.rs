//! What workit needs from this machine: the programs every agent runs in
//! and as, and a forge token. `workit doctor` lists each; the TUI shows
//! what is wrong before the first Work.

use std::env;

use workit_agent::{Accounts, Harness};
use workit_protocol::Need;

/// Each need, and whether this machine meets it.
pub fn examine(accounts: &Accounts) -> Vec<Need> {
    let account = accounts.own(Harness::DEFAULT);
    let need = |what: &str, met, blocks, fix: &str| Need { what: what.into(), fix: fix.into(), blocks, met };
    vec![
        need("bwrap", on_path("bwrap"), true, "install bubblewrap with your package manager"),
        need(&account.program, on_path(&account.program), true, account.install_hint()),
        need("GitHub or GitLab token", workit_forge::signed_in(), false, "run `gh auth login` or set GITLAB_TOKEN to watch private repositories"),
    ]
}

fn on_path(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|path| env::split_paths(&path).any(|folder| folder.join(program).is_file()))
}
