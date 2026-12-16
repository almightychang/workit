# workit

workit keeps each piece of work together: its ticket, workspace, sandboxes and agent
sessions. A person and their agents can then find any work by what it is about, and
the disk holds only the work that is active. The formal model is in `spec/work.qnt` and
`spec/relations.qnt`. This file records the decisions behind it.

## Who does what

- A person works in the TUI:
  - **Delegate**: pick a Work and start its agent.
  - **Monitor**: see which agents wait for them.
  - **Interact**: talk to an agent or steer it, then leave.
  - **Ask the Desk**: talk to the one agent that belongs to no Work. It creates
    Works, keeps their status, body and relations, and delegates them.
- Agents do the rest through the CLI: they add Works and relations, keep a Work's status
  and body current, and finish it. A person who wants a Work finished or dropped tells
  its agent, or the Desk.
- The CLI is the agents' interface. It is designed so agents do not get it wrong:
  stable plain output, and help written for agents. People may run it, but nothing in
  it is shaped for them. `workit` without arguments opens the TUI.
- A person's shells run in sandboxes of their own, the same way an agent does, as many
  per Work as they open, from the sidebar beside a Work's agent.
- Workspaces, sandboxes and sessions follow from these actions. People never manage
  them.

## Work

- A **Work** is a ticket plus the workspace, sandboxes and session made for it.
- Its status says how a person treats it: **inbound**, not wanted yet; **queued**, meant
  to be done; **processing**, being done; **outbound**, sent out and waiting for an
  answer, with nothing to do until one comes; **done**, finished.
  - A person moves it anywhere. workit moves it on what it sees, as the system, even
    while its agent runs:
    - delegating an inbound or queued Work puts it in processing;
    - an answer on a thread of an outbound Work puts it back in processing;
    - a processing or outbound Work through with every thread it watches, a pull
      request among them merged, is done.
  - Its agent sets outbound itself when it sent something out and only waits.
  - Every change to a Work is a revision; one that leaves its text keeps the last.
- A Work in a project may have:
  - a **workspace**: the folder its code lives in.
  - **sandboxes**: each runs one program and closes when that program ends: its agent,
    one at a time, or a person's shells, any number.
  - a **session**: its one agent conversation. The first launch starts it, and every
    later launch resumes it.
- One agent runs per Work at a time. Parallel work means separate Works.
- Relations are information only. A Work is `blocked-by` another, which `blocks` it.
  It `derives-from` another, which `derives-into` it. A Work is blocked while any of
  its blockers is unfinished. Edit refuses a missing target or a cycle, and nothing
  else enforces relations.
- Agents query relations two ways:
  - `workit graph <id>` prints every relation touching a Work, in both directions,
    with each neighbour's status and title.
  - `workit list blocked:yes|no` filters the list.
- Tickets change only through `edit`. It sets the fields it is given and keeps the
  rest. A field is set whole, all relations of one kind included; `""` empties a
  project or a list. There is no adding or removing, and the later edit wins.
- Every `new` and `edit` adds a version of the Work, its facts and text whole, kept
  forever, so an overwritten change can still be read. `history` lists the versions and
  `show --at N` prints one. Restoring is editing the fields back.
- A running agent locks its Work's ticket: only requests from that Work's own sandboxes
  may change it. The server tells which sandbox a request comes from itself, so a
  program cannot pass for another sandbox or for a person.

## Desk

- The Desk is one agent per home and belongs to no Work. It is an agent like a Work's,
  named `desk` where a Work's goes by the Work's id, but it has no workspace.
- It runs in a sandbox in `desk/` in the home. It reads everything and writes only
  there.
- Its sandbox is no Work's, so its requests count as from outside. Like a person, it
  cannot change a ticket while that Work's agent runs.
- Its conversation is kept like a Work's: the first launch starts it, later launches
  resume it, and a restart runs it again if it was running.
- It delegates with `workit launch <id>`, which runs a Work's agent as the TUI's Enter
  does. A person may run it too.
- `workit me` in its sandbox says it is the Desk and prints its guide.
- Nothing stops it. If its program exits, the TUI starts it again.

## Peek and poke

- Agents and people reach one another sandbox to sandbox, with two commands that name a
  sandbox by its id. Anyone may peek or poke any sandbox.
  - `workit show <id>` lists the sandboxes open in a Work under `sandboxes`: its `agent`
    and a person's `shells`. `show --at` leaves them out, since they are not the
    ticket's. A sandbox's id changes whenever its program starts again.
  - `workit peek <sandbox>` prints its screen. Peeking is not seeing: the report a person
    has not seen stays unseen.
  - `workit poke <sandbox> <message>` sends its program a message, pasted whole and sent
    with Enter. Its first line, `# workit poke from <sender>`, names the sending sandbox
    as the server tells it, or `outside` for any process in no sandbox, so the receiver
    can answer the same way.
- A poke goes only to a program that turned on bracketed paste: Claude Code does, and so
  do zsh and bash. A shell runs the message as commands, so an agent can work in a
  person's shell. libghostty encodes the paste and blanks
  its control bytes, so a message cannot end the paste early and type past its sender.
- The server logs each poke, sender and receiver, to `server.log`.
- Nothing limits who pokes whom or how often. Agents may wake each other in a loop, and
  an agent that read a bad instruction may pass it on; the sender line only says where
  a message came from.

## Projects and disk

- A project is a git repository that workit clones from a URL or a local path:
  `workit project add <name> <url>`.
  - Its id never changes and names it everywhere.
  - Its name is any one line, unique, for people.
  - workit does not check that a repository is added only once, or that a name matches
    its repository. That is up to whoever adds it.
- workit's home is `$XDG_DATA_HOME/workit` (`~/.local/share/workit`) and is not
  configured. It is data, since workspaces hold uncommitted work and clones hold the
  Works' branches.

  ```
  workit.db                  tickets, versions and state
  run/workit.sock            the server's socket
  server.lock, server.log    the running server's process id, and its errors
  projects/<project id>      clone
  workspaces/<id>            worktree on branch workit/<id>, cut from origin/HEAD
  desk/                      the Desk's folder
  ```

- Only a Work in a project gets a workspace. Its project is fixed while it has one.
- A workspace is made by the first shell or agent opened for a Work. It ends only with
  release.
- A finished Work is released as soon as no sandbox is open in it.
- An agent may release an unfinished Work with `workit release <id>` to free its disk.
  This is refused while its agent runs. It ends the Work's shells, and the Work keeps its
  status.
- There is no limit on how many Works are active or how many agents run at once.
- What matters is kept in git. Everything else in a workspace is dropped once its
  folder is deleted:
  - Whoever finishes or releases a Work commits first. `edit` that finishes a Work and
    `release` are both refused while its workspace has uncommitted changes. Dropping
    them is done with git in the workspace, not by workit.
  - Finishing is the consent. Changes made after it are dropped with the workspace.
  - The branch is kept, so reopening and launching resumes from it.
- Deleting folders is not part of the domain. Release only removes the workspace from
  the database, and the server's `workspace` module makes the folders follow:
  - A released folder waits 10 minutes. Then it is deleted on a thread of its own, one
    folder at a time, so the event loop thread never waits on a large folder.
  - A Work opened again while its folder waits takes it back as it was, uncommitted
    changes and build caches included. Reopening a finished Work is mostly that.
  - While a Work's folder is being deleted, opening the Work is refused, for the moment
    it takes.
  - When the server starts, every workspace folder the database does not name is left
    from before, perhaps half deleted. It is deleted at once and never taken back; a
    Work opened before then gets a new worktree from its branch.
  - A clone of a project whose request failed or crashed before it committed is deleted
    when the server starts. A project's id is never made again, so it stands in the way
    of nothing until then.
- Large data outside git will have its own lifecycle. It is not designed yet.

## Sandboxes

- Sandboxes use plain bwrap for disk isolation only. A sandbox:
  - binds `/` read-only
  - binds its folder writable, along with `~/.claude`, `~/.claude.json` and
    `~/.codex`; a Work's sandbox also binds its project clone's `.git`
  - binds the server's socket folder, `run/`, read-only, so the `workit` inside reaches
    the server wherever the home is, even under `/tmp`
  - gets a fresh `/tmp`, `--unshare-pid` and `--die-with-parent`
  - points `CARGO_TARGET_DIR` into its folder
- A sandbox runs on a terminal the server keeps. A person's sandbox runs their shell.
- Claude runs in auto mode, `--permission-mode auto`.
- A sandbox sets `DISABLE_AUTOUPDATER`, since Claude cannot update itself there: its
  install folder is read-only, and the failed update shows as a warning.
- Codex is not supported yet: it gets no guide and reports no status. What is known of
  it is kept here for when it is.
- Codex runs with `--no-daemon`, because its daemon escapes the sandbox. Its own
  sandbox is off.
- Claude cannot save `~/.claude.json` from inside a sandbox. It writes a new file
  beside it and renames it over, and the home is read-only there (seen with strace on
  cc 2.1.346). A trust answered in a sandbox is therefore lost and asked again on every
  launch.
  - Instead, before a sandbox starts, the server records its folder as trusted in
    `~/.claude.json`: the project's clone for a Work, which its worktree follows, or
    `desk/` for the Desk.
  - It takes Claude's own lock, `~/.claude.json.lock`, and replaces the file the same
    way Claude does.
  - This is the one place workit writes Claude's files, and it depends on their
    layout. If recording fails, the error is logged and the launch goes on.

## Sessions and restart

- Every agent starts with a workit guide appended to its system prompt.
  - A Work's agent learns which Work it is on and the commands to read and move it.
  - The Desk learns how to use workit for all Works.
  - The guides live in the server, so they apply to resumed conversations too and
    never touch the repository.
- A sandbox's PATH leads with the server's own folder, so the `workit` an agent runs is
  the server's version.
- Agent transcripts are not owned by workit.
  - Resume by session id works from any directory, even after the workspace is deleted
    and recreated (checked with cc 2.1.346 and codex 0.162.1). Only directory-filtered
    pickers need the same path.
  - Claude saves no transcript until a message is sent, and resuming one it never saved
    exits at once. So a launch resumes only when the transcript exists
    (`~/.claude/projects/<folder path, non-alphanumerics as ->/<session>.jsonl`), and
    otherwise starts the same session id afresh. An agent stopped before anyone spoke
    to it loses nothing.
- Agents report their own status through OSC 7501, the Program Status Protocol:
  working, blocked (a question or a permission), done, idle or error.
  - A sandbox's terminal answers the protocol's query, which Claude Code needs before
    it reports. It keeps the last report (checked with Claude Code 2.1.346 and Codex
    0.177.4).
  - The server observes this status. No rule decides on it, and it is not stored.
- Terminals do not survive a server restart or a reboot. On restart, every agent that
  was running, the Desk included, runs again in a new sandbox and resumes its session
  by id. Every shell is gone.

## Server

- One workit server per home owns all state and handles one request at a time.
- The server owns the sandboxes. They are its child processes, and only it opens,
  closes and restarts them.
  - Clients only ask. Interacting only watches and types, and a client leaving changes
    nothing.
  - When the server dies, its sandboxes end with it.
- The CLI and the TUI are both clients of the server over one socket, `run/workit.sock`,
  whose folder is also bound into every sandbox.
- The server tells who asks from the connection: the peer process, by `SO_PEERCRED`,
  and the open sandbox whose program it descends from, or none for a person. Clients
  claim nothing; the kernel gives the process id as the server sees it, even from a
  sandbox's own pid namespace.
- A client that finds no server starts `workit server`.
  - The server holds `server.lock`, so only one runs, writes its process id there, and
    writes its errors to `server.log`.
  - A `workit` inside a sandbox never starts a server; with no answer it is refused.
    So a home its sandbox cannot see never gets a second server that would collect
    the workspace.
- `workit server stop` signals the server's process and waits for the lock. It needs no
  request, so it can stop a server too old to understand this client. Agents run again
  when the next server starts.
- Connections are read on a tokio runtime. The state lives on the event loop thread,
  which takes events from one inbox, one at a time, and sleeps while none comes:
  - a client's request, with the process that sent it
  - the end of work the server started outside the thread, such as a sandbox whose
    program ended, which it then closes
- Work that would keep the event loop thread waiting runs on a thread of its own, and
  says in the inbox when it ends.
- Each message is a length followed by a postcard body.
- A connection carries requests one after another, each answered before the next.
- Each request carries the client's build, a hash of its executable, and is refused
  unless the server is the same build. The server handles commands itself, so a
  rebuilt workit must not reach a server running the old one, whether the messages
  changed or only what a command does. After a rebuild, `workit server stop` and the
  next command start the new build.
- The CLI sends one request. The TUI keeps asking, so the server keeps no
  subscriptions. The requests are:
  - **Run** carries a command line, its directory, and stdin when it is piped. The
    server answers with **Output**: stdout, stderr and exit
    code. A local project path is read from the client's directory.
  - **Overview** answers what the screens show:
    - the Desk's agent
    - for every Work: id, project, status, title, whether it is blocked, the Works it
      is blocked by and derives from, whether it has a conversation to resume, the
      shells' sandboxes, and what its workspace and sandboxes use
    - for each running agent: its program, uptime, sandbox, and last reported status
      with whether anyone has looked since
  - **Launch** runs an agent, a Work's by its id or the Desk by `desk`, resuming its
    conversation, and names the new sandbox.
  - **Stop** ends an agent, keeping its conversation and a Work's workspace.
  - **Release** ends a Work's workspace, keeping its branch, and is refused while the
    workspace holds uncommitted changes.
  - **OpenShell** opens a person's shell in a Work's workspace and names the new
    sandbox.
  - **Screen** returns a sandbox's screen frame at the client's size and resizes the
    sandbox's terminal to it.
  - **Input** types bytes into a sandbox.
- The core does no IO; the server's store owns persistence.
  - Tickets are not shared across machines and are not backed up to git.
  - Protecting the database is ordinary file backup, perhaps a `VACUUM INTO` snapshot.
    That is decided when backup is built.

## TUI

- The TUI has three views, switched with 1, 2 or 3, driven by the arrow keys or the
  mouse. Every list of Works is a table in a box that scrolls with the selection,
  with a scrollbar on its border when it does, and is lit while it holds the selected
  Work. The TUI is drawn with ratatui's own widgets wherever one fits.
  - **Inbox** lists the Works whose agent waits for a person: any reported status but
    working. Works no one has looked at come first, then the longest waiting.
  - **Works** shows inbound, queued, processing, outbound and done, one box each, one
    line per Work.
    - Each box's title carries its status icon. Within a box, Works with a running agent
      come first, each group the most recently changed first.
    - Three boxes stay open and the others fold to their icon and count. The open boxes
      slide by one only when the selection moves past them.
    - A click on a folded box selects its first Work.
  - **Agents** lists every Work holding a workspace with what it uses: its agent
    program and uptime, its sandboxes, and their CPU, memory and disk.
    - The top line totals workspaces, sandboxes, memory and disk, when they fit whole.
    - The server reads CPU and memory from /proc at most every 5 seconds. It walks the
      workspaces for disk use in the background every 5 minutes.
- Each row starts with what its agent asks of the person, not its exact state:
  - a red `!` to look at it: it asks something, finished its turn, sits idle or failed.
    Inbox says which, and for how long.
  - a grey `!` once someone has looked and left it for later
  - a spinner while it works or starts, meaning leave it be
  - nothing without an agent, paused ones included

  Looking means the agent's screen was shown since its status last changed. The server
  keeps this beside the status, in memory; both end with the sandbox.
- Outside Works, a row shows the Work's status as a clock face, filling up and ripening
  from grey to green: ◌ inbound, ○ queued, ◔ processing, ◕ outbound, ● done.
- Enter or a double-click interacts with the Work's agent. If no agent runs, it delegates
  the Work. While a person interacts, the sandbox's screen fills the TUI and every key goes to it except
  Ctrl-Space, which leaves it. The bottom line names the Work and the sandbox's id, so a
  person can name it to an agent.
- Beside a Work's sandbox, a sidebar lists the Work's agent, then the person's shells,
  then `+ shell`. A click moves to a sandbox or opens a shell and moves there; no key
  does. A shell that exits hands back to another sandbox of the Work, or to the list
  when none is left. The Desk has no workspace, so no sidebar.
- The mouse over the screen a person interacts with goes to its program as in any terminal: the server
  encodes it with libghostty's encoder from the program's own mouse modes, so a
  program that never asked for the mouse gets nothing. Selecting and copying are left
  to the program.
- Space brings up the Desk from any view, as a view of its own under the top line in
  place of the list, and Ctrl-Space leaves it as it leaves an agent. Every key but Ctrl-Space goes to the Desk while it is up.
  - The TUI starts the Desk whenever it finds it stopped.
  - The top line shows it left of the views, `[Space] Desk`, with what it asks the same
    way a row does, and lit while it is up.
- d pauses the selected Work's agent, asking first if it is working. The agent stops
  and its sandbox ends, while the workspace and conversation stay. Enter resumes it.
- x releases the selected Work's workspace, as `workit release` does.
  - The branch stays.
  - Uncommitted changes refuse the release. Dropping them is left to git in the
    workspace.
  - A running agent refuses it; pause it first with d.
  - The Work's shells end with the workspace.
- Tab shows the selected Work over most of the screen:
  - first two trees: History, along derives-from, and Dependencies, along blocked-by
    - Each tree holds every Work that comes before the selected one and every Work
      that comes after it, however far, from the earliest down.
    - The selected Work is marked.
    - Relations can join again, so a Work met a second time is marked ↑ and not
      followed.
    - The TUI draws the trees from Overview, which carries each Work's relations.
  - then the Work's ticket as `workit show` prints it

  The view scrolls, and Tab or Esc closes it. It is read-only: agents change tickets.

## Terminals

- Goal: click any running agent and talk to it with a full terminal, from the local
  machine or over SSH from several machines.
- The server owns each sandbox's screen: a PTY feeding a libghostty-vt terminal
  (crates.io `libghostty-vt`, built with Zig).
- Clients are thin. They draw the screen frames the server sends and forward keys,
  encoded as a terminal would send them. Several clients may interact with one at once.
- Colors follow the user's terminal. The client asks the terminal for its colors (OSC
  10, 11, 4), and the server sets them as the terminal defaults. Replies are
  recognized whenever they arrive, since late replies over SSH would otherwise reach
  the program as typing.
- Rejected:
  - dtach: no scrollback, one viewer
  - tmux: cannot host our sidebar
  - herdr plugins: cannot replace its sidebar

  herdr's terminal approach is absorbed, not its workspace model.

## Forges

- Goal: notice what changes on a Work's issues and pull requests on GitHub and GitLab,
  without a person or an agent polling for it. A GitLab merge request is a pull
  request here.
- A Work watches an issue or a pull request by its page, spelled the one way every
  address of it reads back as: `workit watch <id> <url>`, `workit unwatch <id> <url>`.
  - A pull request made from the Work's branch, `workit/<id>`, is watched without
    asking. Unwatching it lasts only until the next look finds it again.
  - Watching changes no Work, so it adds no version.
  - A page no Work watches any more is forgotten, with what was seen of it.
- The server looks every 5 minutes, at the pages of unfinished Works and for pull
  requests on their branches, on a thread of its own; a newly watched page is looked at
  at once. A forge that asks to wait ends the look, and the next waits as long as it
  asked.
- What a look saw goes to the core, which keeps it and says what changed since the last
  look: the state, comments added, and the CI's result. The first look only sets what
  later ones are told apart from. What changed is kept for good, and
  `workit events <id>` prints it.
- Acting on what changed, such as telling the Work's agent, comes next.
- workit polls; it takes no webhooks. Both forges ask for webhooks first, but a server on
  a person's machine has no address the forge can reach.
- An issue or a pull request is read from its own REST resource, with the ETag of the
  last answer:
  - GitHub answers 304 while it is unchanged, and a 304 does not count against its
    rate limit when the request carries a token.
  - GitLab answers 304 too, though its documentation does not say so, and counts it
    (seen on gitlab.com, 2026-12).
  - A snapshot of it holds its title, state (open, closed or merged), when it last
    changed, how many comments others wrote on it, and its CI's result (pending, passed or
    failed). Whether it changed is the core's to decide.
  - Others are anyone but the token's owner, asked once per host: the person, or their
    agents, which use the person's token, so what they wrote is no news to them.
    Comments are counted only when the thread itself changed, which a new comment or
    review makes it do, though GitHub's ETag was once seen to lag a review by a few
    seconds (2026-12).
    - GitHub: the issue's comments, and a pull request's review comments and reviews.
    - GitLab: the notes people wrote. Notes need a token even on a public project
      (seen on gitlab.com, 2026-12), so without one every person's are counted.
    - Without a token, the owner is unknown and everyone counts.
  - On GitHub, a pull request's CI is its latest commit's check runs (GitHub Actions)
    and statuses (other CI services), resources of their own that the pull request's
    ETag does not cover. While the pull request is open they are asked at every look,
    each with its own ETag; a check-runs request answered 304 did not count against
    the rate limit (2026-12).
  - The worst check decides: any failure, then any check still running. A commit with
    no statuses is said to be pending by GitHub; workit reads it as having none.
  - On GitLab, a merge request carries its latest pipeline, so its own ETag covers
    its CI: the ETag is the start of the answer's SHA-256 (seen on gitlab.com,
    2026-12). A pipeline left waiting for a person's manual job has passed what runs by
    itself.
  - What the forge keeps between two fetches of a thread, the last snapshot and its
    ETags, is the forge's own; the server holds it in memory and hands it back.
- A repository is asked for its pull requests by branch, which finds a Work's own from
  `workit/<id>`.
- Neither forge publishes a Rust client; their documentation lists only third-party
  ones. The forge calls the REST APIs with ureq, through the system's OpenSSL, so no
  TLS crate needs a licence beyond the allowed ones.
- Tokens are borrowed, never stored:
  - GitHub: `GH_TOKEN` or `GITHUB_TOKEN` for github.com, the enterprise variables
    elsewhere, then `gh auth token --hostname <host>`.
  - GitLab: `GITLAB_TOKEN`, sent only to the host `GITLAB_HOST` names, gitlab.com by
    default, as glab does. Without it, public projects are read anonymously. Reading
    glab's stored token is not built.

## Crates

- `workit-core` is the functional core: the state and the rules for changing it.
  - It does no IO. Its dependencies give it no database, process or terminal, and
    ast-grep keeps it off `std`'s IO.
  - The state holds only the facts rules decide on: a Work's status, project and
    relations; the workspaces; every agent's conversation and sandbox, the Desk's
    among them; and the Works' shells.
  - A Work's title, created date and body are for people. No rule reads them, so they
    stay out of the core.
  - An action is a function in the module of what it changes: `project`, `work`,
    or `workspace`, which also holds the agents and the shells. It changes a
    `&mut State` or refuses with a message for a person. A refused state is thrown
    away.
  - `watch` holds which Work watches which forge page and what was last seen of each,
    and decides what changed between two looks and which pages to look at.
- `workit-server` is the shell around the core.
  - A request is an `Action`, one of the core's actions as data. It reads the state in
    an immediate transaction, runs the action on a copy, and writes only the rows that
    differ. The Desk's conversation and sandbox are a row
    of their own, since a Work's rows must name a Work.
  - The disk and the sandboxes follow the same difference, before the commit: a new
    project is cloned, a new workspace gets a worktree, a new sandbox starts. A closed
    sandbox ends after the commit, and an ended workspace's folder waits to be deleted.
  - A refusal or a failure throws the copy away, rolls back, and ends what it started.
  - Works' versions sit in their own tables beside the state; the latest holds a Work's
    text. A request reads none of them. An action that creates or changes a Work
    carries the text of its new version, and the request adds that version in the same
    transaction, so no Work changes without one. `show`, `list` and `history` read versions directly, since
    they decide nothing.
  - What changed on a watched page is kept the same way: the look's action carries
    it out of the core, and the request adds it in the same transaction.
  - The `watch` module schedules looks at the forges and runs each on a thread of its
    own; what it saw comes back through the inbox as an action.
- `workit-protocol` holds the messages clients and the server exchange over the socket,
  and how they are framed. A client needs nothing else from workit.
- `workit-tui` is the TUI's functional core: what the screen shows and what a person's
  input asks for.
  - `App` takes an `Input` and returns the `Effect`s it asks for; drawing reads `App`
    with ratatui's widgets; a terminal event becomes an `Input` with the time given.
  - It reads no terminal and talks to no server. ast-grep keeps it off `std`'s IO, and
    cargo-deny keeps it from depending on `workit-server`.
- `workit-forge` talks to GitHub and GitLab over the web, and to nothing else.
  - It asks and turns the answers into the core's values, such as a snapshot; it
    decides nothing.
  - `lib.rs` is the one interface, sending each call to `github` or `gitlab` by the
    thread's or repository's site. A thread's page tells the site by its shape; a
    repository's clone address only by its host's name.
  - cargo-deny keeps ureq to it, and it only to the server.
  - Its tests against the real forges are ignored unless asked for.
- `workit-cli` is the `workit` binary.
  - As a client, it sends the command line over the socket.
  - Its TUI module is the shell around `workit-tui`: it reads the terminal's events,
    asks the server, and carries out the effects.
  - `workit server` runs `workit-server`'s `serve` with the CLI's command handler. So
    parsing, the ticket text and output stay in the CLI while they run in the server.
- Rules between crates are checked by cargo-deny.
