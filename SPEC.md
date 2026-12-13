# workit

workit keeps each piece of work, its ticket, its workspace, its sandboxes and its agent
sessions, together, so a person and their agents can find any work by what it is about
and the disk holds only the work that is active. The formal model is `spec/work.qnt` and
`spec/relations.qnt`; this file records the decisions behind it.

## Work

- A **Work** is a ticket plus the workspace, sandboxes and sessions made for it.
- A **workspace** is the folder a Work's code lives in. A **sandbox** is one program
  (an agent or a shell) confined with bwrap inside that workspace; it closes when the
  program ends. A **session** is an agent conversation, started, stopped and resumed
  through launch.
- One running session per workspace. Parallel work means separate Works.
- People work inside sandboxes too, the same way agents do.
- Relations (blocked-by, derived-from) are information only: apply refuses missing
  targets and cycles, and nothing else enforces them.

## Server

- One workit server per `$WORKIT_HOME` owns all state and handles one request at a time.
- The CLI and the TUI are both clients of the server over a socket. Clients start the
  server when it is not running. The shape of the IPC is still open.
- Tickets live in the server's SQLite database and change only through `apply`
  (edit-the-whole-ticket style); sandboxes see a read-only `work.md`.
- The domain does no IO; the store owns persistence. There is no sharing across machines
  and no git backup of tickets. Protecting the database is ordinary file backup, perhaps
  a `VACUUM INTO` snapshot, decided when backup is built.
- A running session locks its ticket: only requests from that Work's own sandboxes may
  change it. The server tells sandboxes apart by a socket per sandbox.

## Projects and disk

- A project is named `owner/repo`; `workit project add <name> <url>` clones it.
- Layout under `$WORKIT_HOME` (its default location is still open):

  ```
  workit.db
  projects/<owner>/<repo>    clone
  workspaces/<id>            worktree on branch workit/<id>, cut from origin/HEAD,
                             reused when the Work is launched again
  ```

- Only a Work in a project gets a workspace, and its project is fixed while it has one.
- What matters is kept in git; everything else in a workspace is dropped on release.
  Release needs the Work finished, no open sandbox and no pending restore. There is no
  dirty check: whoever finishes commits first. The branch is kept, so reopening and
  launching resumes from it.
- Deleting folders is not part of the domain. Release only removes the workspace from
  the database; folders of Works that are not Active are garbage, collected when the
  server starts and before it makes a new folder.
- Large data outside git will have its own lifecycle; not designed yet.

## Sandboxes

- Plain bwrap, disk isolation only: `--ro-bind / /`, bind the workspace, `~/.claude`,
  `~/.claude.json`, `~/.codex` and the project clone's `.git`, `--unshare-pid`, and point
  `TMPDIR` and `CARGO_TARGET_DIR` into the workspace.
- Codex runs with `--no-daemon` (its daemon escapes the sandbox) and its own sandbox off.

## Sessions and restore

- Agent transcripts are not owned by workit. Resume by session id works from any
  directory, even after the workspace is deleted and recreated (checked with cc 2.1.346
  and codex 0.162.1); only directory-filtered pickers need the same path. If a
  transcript is gone, the agent starts fresh with the ticket as context.
- Terminals do not survive a server restart or a reboot. Sessions that were running come
  back through restore, which resumes them by session id.

## Terminals

- Goal: click any active sandbox and talk to its agent with a full terminal, from the
  local machine or over SSH from several machines, in a TUI whose sidebar follows
  project → Work → sandboxes.
- The server owns each sandbox's screen: a PTY feeding a libghostty-vt terminal
  (crates.io `libghostty-vt`, built with Zig). Clients are thin: they draw the sidebar
  and the screen frames the server sends, and forward keys. Several clients may attach.
- Colors follow the user's terminal: the client asks it for its colors (OSC 10, 11, 4)
  and the server sets them as the terminal defaults. Replies are recognized whenever
  they arrive, since late replies over SSH would otherwise reach the program as typing.
- Rejected: dtach (no scrollback, one viewer), tmux (cannot host our sidebar), herdr
  plugins (cannot replace its sidebar). herdr's terminal approach is absorbed, not its
  workspace model.
- Sidebar details are decided with the other interfaces.

## Crates

- `workit-server` (domain, SQLite store, disk) and `workit-cli`, split at the process
  boundary. Layer rules inside a crate are checked by ast-grep; rules between crates by
  cargo-deny.
