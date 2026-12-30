# workit

workit runs coding agents, one per change, and brings to you only what needs you.

Each Work is one change and everything it takes: a brief, a Claude Code agent of its
own, a git worktree, and the pull requests and issues it watches. Agents run in
bubblewrap sandboxes, so they run in Claude Code's auto mode.

## Requirements

To run:

- Linux
- [bubblewrap](https://github.com/containers/bubblewrap) (`bwrap`)
- [Claude Code](https://docs.claude.com/en/docs/claude-code) (`claude`), signed in
- git
- to watch private repositories: `gh auth login`, or `GITLAB_TOKEN` (and `GITLAB_HOST`)

To build:

- Rust, stable (edition 2024)
- [Zig](https://ziglang.org/download/) 0.15, which builds libghostty
- pkg-config and OpenSSL's headers (`libssl-dev` on Debian and Ubuntu)
- network access on the first build, which fetches Ghostty's source

## Install

```sh
git clone https://github.com/almightychang/workit.git
cd workit
cargo install --path crates/workit-cli --locked
workit doctor
```

This puts `workit` in `~/.cargo/bin`. `workit doctor` checks bwrap, claude and a
forge token, and shows who is signed in to each account.

## Start

```sh
workit
```

opens the TUI. With no Work yet it shows what a Work is and how Works are done; press
Space to talk to the Desk, the agent that adds your repositories and writes and
launches your Works. `workit tutorial` prints the whole guide.

## Upgrade

```sh
git pull
cargo install --path crates/workit-cli --locked
workit server stop
```

The server keeps running the build it started with, and refuses a newer client until
it is stopped. The next `workit` starts the new one, and the agents that were running
resume their conversations.

## Where things are

- `~/.local/share/workit/` (or `$XDG_DATA_HOME/workit/`): the database
  `workit.db`, the repositories, the workspaces, the accounts you added with
  `workit login` and `server.log`.
- `workit server stop` ends the server and its agents; nothing else runs in the
  background.

## Uninstall

```sh
workit server stop
cargo uninstall workit-cli
rm -rf ~/.local/share/workit
```
