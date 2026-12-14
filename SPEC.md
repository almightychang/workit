# workit

workit keeps each piece of work, its ticket, its workspace, its sandboxes and its agent
sessions, together, so a person and their agents can find any work by what it is about
and the disk holds only the work that is active. The formal model is `spec/work.qnt` and
`spec/relations.qnt`; this file records the decisions behind it.

## Who does what

- A person does three things, all in the TUI:
  - **Delegate**: pick a Work in the Works view and start its agent.
  - **Monitor**: see which sessions wait for them. Agents report their own status
    through OSC 7501, the Program Status Protocol: working, blocked (a question or a
    permission), done, idle or error. A sandbox's terminal answers the protocol's query,
    which Claude Code needs before it reports, and keeps the last report (checked with
    Claude Code 2.1.346 and Codex 0.177.4). The server observes this; it is not a fact
    the rules decide on, and is not stored.
  - **Interact**: attach to a session to talk or steer, and leave.
- Agents do the rest through the CLI, from outside the server or inside a sandbox: they
  add Works and their relations, keep a Work's status and body current, and finish it.
  An agent in a sandbox learns its Work, sandbox and session from `workit me`; the
  Desk learns that it is the Desk, with its guide.
  A person who wants a Work finished or dropped tells its agent.
- Workspaces, sandboxes and sessions follow from these actions; people never manage them.
- People use the TUI and later a GUI, and ask agents for everything else, adding a
  project included. The CLI is the agents' interface: it is designed so agents do not
  get it wrong, with stable plain output and help written to agents. People may run it,
  but nothing in it is shaped for them. `workit` without arguments opens the TUI.

## Work

- A **Work** is a ticket plus the workspace, sandboxes and sessions made for it.
- A **workspace** is the folder a Work's code lives in. A **sandbox** is one program
  (an agent or a shell) confined with bwrap inside that workspace; it closes when the
  program ends. A **session** is a Work's one agent conversation: the first launch
  starts it and every later launch resumes it. The Desk's is the one session that
  belongs to no Work.
- One agent runs per Work at a time. Parallel work means separate Works.
- People work inside sandboxes too, the same way agents do.
- Relations are information only: edit refuses missing targets and cycles, and nothing
  else enforces them. A Work is `blocked-by` another, which `blocks` it, and
  `derives-from` another, which `derives-into` it. A Work is blocked while any of its
  blockers is unfinished.
- Agents set relations in a Work's text and query them two ways: `workit graph <id>`
  prints every relation touching a Work, both directions, with each neighbour's status
  and title; `workit list blocked:yes|no` filters the list.

## Server

- One workit server per home owns all state and handles one request at a time.
- The server owns the sandboxes: they are its child processes, and only it opens,
  closes and restarts them. Clients ask; attaching only watches and types, and a client
  leaving changes nothing. When the server dies its sandboxes end with it.
- The CLI and the TUI are both clients of the server over one socket,
  `workit.sock` in the home, also bound into every sandbox. A client that finds no
  server starts `workit server`, which holds `server.lock` so only one runs, writes its
  process id there and its errors to `server.log`. `workit server stop` signals that
  process and waits for the lock; it needs no request, so it ends a server too old to
  understand this client. Its agents run again when the next server starts.
- Connections are answered on a tokio runtime. The state lives on one owner thread, which
  runs commands one at a time and, between them, closes sandboxes whose programs ended.
- Each message is a length followed by a postcard body. A connection carries requests
  one after another, each with the client's version, refused if it is not the server's,
  and each answered before the next. The CLI sends one; the TUI keeps asking, so the
  server keeps no subscriptions:
  - **Run** carries a command line, its directory, stdin when it is piped, and the
    sandbox it comes from; the server answers with an **Output**: stdout, stderr and exit
    code. A local project path is read from the client's directory.
  - **Overview** answers every Work as the screens show it: id, project, status, title,
    whether it is blocked, the Works it is blocked by and derives from, whether it has
    a conversation to resume, what its workspace and sandboxes use, and its running
    agent's program, uptime, sandbox and last reported status.
  - **Launch** runs a Work's agent, resuming its conversation, and names the new
    sandbox; **Stop** ends it, keeping the workspace and the conversation.
  - **Screen** answers a sandbox's screen frame at the client's size, resizing the
    sandbox's terminal to it; **Input** types bytes into a sandbox.
- Tickets live in the server's SQLite database and change only through `edit`, which
  sets the fields it is given and keeps the rest. A field is set whole, relations of a
  kind included, and `""` empties a project or a list; there is no adding or removing,
  and the later edit wins.
- Every `new` and `edit` adds a version of the Work, its facts and text whole, kept
  forever, so an overwritten change can still be read. `history` lists the versions and
  `show --at N` prints one; restoring is editing the fields back.
- The core does no IO; the server's store owns persistence. There is no sharing across machines
  and no git backup of tickets. Protecting the database is ordinary file backup, perhaps
  a `VACUUM INTO` snapshot, decided when backup is built.
- A running agent locks its Work's ticket: only requests from that Work's own sandboxes may
  change it. A sandbox's programs carry `WORKIT_SANDBOX`, and the server believes the
  sandbox a request names: the lock guards against mistakes, not against an agent
  that lies.

## Projects and disk

- A project is a git repository workit clones, from a URL or a local path:
  `workit project add <name> <url>`. Its id never changes and names it everywhere; its
  name is any one line, unique, for people. workit does not check that a repository is
  added only once or that a name matches its repository; that is up to whoever adds it.
- workit's home is `$XDG_DATA_HOME/workit` (`~/.local/share/workit`); it is not
  configured. It is data, since workspaces hold uncommitted work and clones hold
  the Works' branches. A `workit` inside a sandbox never starts a server; with no answer
  it is refused, so a home its sandbox cannot see never gets a second server that would
  collect the workspace. Layout:

  ```
  workit.db
  projects/<project id>      clone
  workspaces/<id>            worktree on branch workit/<id>, cut from origin/HEAD,
                             reused when the Work is launched again
  ```

- Only a Work in a project gets a workspace, and its project is fixed while it has one.
- A workspace is made by the first shell or agent opened for a Work and ends with its
  release; nothing else makes or ends one.
- A finished Work is released as soon as no sandbox is open in it. An agent may also
  release a Work that is not finished, with `workit release <work id>`, to free its
  disk; that is refused while a sandbox is open in it, and the Work keeps its status.
- There is no limit on how many Works are Active or how many sessions run at once.
- What matters is kept in git; everything else in a workspace is dropped on release.
  Whoever finishes or releases commits first: `edit` that finishes a Work, and
  `release`, are refused while its workspace has uncommitted changes, unless `--force`
  drops them. Finishing is the consent; changes made after it are dropped with the
  workspace. The branch is kept, so reopening and launching resumes from it.
- Deleting folders is not part of the domain. Release only removes the workspace from
  the database; a folder the database does not name is garbage, collected before every
  command: the workspace of a Work that is not Active, and the clone of a project whose
  request failed or crashed before it committed.
- Large data outside git will have its own lifecycle; not designed yet.

## Sandboxes

- Plain bwrap, disk isolation only: `--ro-bind / /`, bind the workspace, `~/.claude`,
  `~/.claude.json`, `~/.codex` and the project clone's `.git`, give it a fresh `/tmp`,
  `--unshare-pid`, `--die-with-parent`, and point `CARGO_TARGET_DIR` into the workspace.
- A sandbox runs on a terminal the server keeps: a person's sandbox runs their shell.
- Codex runs with `--no-daemon` (its daemon escapes the sandbox) and its own sandbox off.
- The server sets the table before an agent starts: the worktree exists, and Claude runs
  with `--dangerously-skip-permissions`, since the sandbox is what keeps it in bounds.
  Claude cannot save anything to `~/.claude.json` from inside a sandbox: it writes a
  new file beside it and renames it over, and the home is read-only there (seen with
  strace on cc 2.1.346). So a trust answered in a sandbox is lost and asked again on
  every launch. Instead the server records the project's clone as trusted in
  `~/.claude.json` before a sandbox starts, taking Claude's own lock
  (`~/.claude.json.lock`) and replacing the file the same way; a worktree follows its
  clone's trust. This is the one place workit writes Claude's files, and it depends on
  their layout. A failure to record it is logged and the launch goes on.

## Sessions and restart

- Every agent starts with Claude Code's Remote Control on, named by its Work's id, so a
  person can also reach it from the phone or claude.ai.
- Every agent starts with workit's guide appended to its system prompt: which Work it is
  on and the commands to read and move it. The guide lives in the server, so it applies
  to resumed conversations too and never touches the repository. A sandbox's PATH leads
  with the server's own folder, so the `workit` an agent runs is the server's version.
- Agent transcripts are not owned by workit. Resume by session id works from any
  directory, even after the workspace is deleted and recreated (checked with cc 2.1.346
  and codex 0.162.1); only directory-filtered pickers need the same path. Claude saves
  no transcript until a message is sent, and resuming one it never saved exits at once.
  So a launch resumes only when the transcript is there
  (`~/.claude/projects/<workspace path, non-alphanumerics as ->/<session>.jsonl`), and
  otherwise starts the same session id afresh; an agent stopped before anyone spoke to
  it loses nothing.
- Terminals do not survive a server restart or a reboot. Sessions that were running come
  back on restart: every agent that was running runs again in a new sandbox, resuming
  its session by id, and every shell is gone.

## Desk

- The Desk is one agent per home that belongs to no Work: a person talks to it to create
  Works, set their status, body and relations, and delegate them. It is the one session
  outside a Work.
- It runs in a sandbox like any agent, in `desk/` in the home: it reads everything and
  writes only there. Its sandbox is no Work's, so its requests count as from outside:
  like a person, it cannot change a ticket while that Work's agent runs.
- Its conversation is kept like a Work's: the first launch starts it, later ones resume
  it, and a restart runs it again if it was running. Its guide says how to use workit
  for all Works rather than one.
- It delegates with `workit launch <id>`, which runs a Work's agent as the TUI's Enter
  does; a person may run it too.

## Terminals

- Goal: click any running agent and talk to it with a full terminal, from the local
  machine or over SSH from several machines.
- The TUI has three views, switched with 1, 2 or 3, each one list driven by keys
  or the mouse:
  - **Inbox** lists the Works whose agent waits for a person (any reported status
    but working): those no one has looked at since first, then longest waiting.
    It shares the screen in halves with the Desk's screen, each in a box, the one
    the keys go to lit. The TUI starts the Desk whenever it
    finds it stopped; → or a click on it gives it the keys, and Ctrl-] takes them
    back.
  - **Works** shows backlog, to-do, in-progress, in-review and done, each in a box,
    one line per Work, marking each running agent. Each box's title carries its
    status icon, and the box holding the selected Work is lit.
    Three boxes stay open and the others fold to their icon and count; the open
    ones slide by one only when the selection moves past them, and a click on a
    folded box selects its first Work; a box scrolls with the selection and shows how many
    Works are out of sight above and below. Closed Works are left to the CLI.
  - Each row starts with what its agent asks of the person, not its exact state: a
    red ! to look at it (it asks something, finished its turn, sits idle or failed;
    Inbox says which and for how long), a grey ! once someone has looked and left it
    for later, a spinner to leave it be while it works or starts, and nothing without
    an agent, paused ones included. Looking means its screen was shown since it
    last changed status; the server keeps that beside the status, in memory, as both
    end with the sandbox. Outside Works, the Work's status follows as a clock face
    filling up and ripening from grey to green: ◌ backlog, ○ to-do, ◔ in-progress, ◕ in-review, ● done, ⊘ closed.
  - **Agents** lists every Work holding a workspace with what it takes: its agent
    program and uptime, its sandboxes, and their CPU, memory and disk. The top line
    totals workspaces, sandboxes, memory and disk. The server reads CPU and memory
    from /proc at most every 5 seconds, and walks the workspaces for disk use in the
    background every 5 minutes.
  - Enter or a double-click attaches to the Work's agent, or delegates the Work when
    none runs. Attached, the sandbox's screen fills the TUI and every key goes to it
    but Ctrl-], which detaches.
  - d pauses the selected Work's agent, asking first while it works: it stops, ending
    its sandbox, while the workspace and conversation stay.
    Enter resumes it.
  - x releases the selected Work's workspace, as `workit release` does: the branch
    stays, and uncommitted changes refuse it, their dropping left to the CLI. A
    running agent is paused first.
  - Tab shows the selected Work over most of the screen: first two trees, History
    along derives-from and Dependencies along blocked-by, each holding every Work that
    comes before the selected one and every Work that comes after it, however far,
    from the earliest down, with the selected Work marked; then its ticket as
    `workit show` prints it. Relations can join again, so a Work met a second time is
    marked ↑ and not followed. The TUI draws the trees from Overview, which carries
    each Work's relations.
    It scrolls and closes with Tab or Esc. It is read-only: agents change tickets.
- The server owns each sandbox's screen: a PTY feeding a libghostty-vt terminal
  (crates.io `libghostty-vt`, built with Zig). Clients are thin: they draw the screen
  frames the server sends and forward keys, encoded as a terminal would send them.
  Several clients may attach.
- Colors follow the user's terminal: the client asks it for its colors (OSC 10, 11, 4)
  and the server sets them as the terminal defaults. Replies are recognized whenever
  they arrive, since late replies over SSH would otherwise reach the program as typing.
- Rejected: dtach (no scrollback, one viewer), tmux (cannot host our sidebar), herdr
  plugins (cannot replace its sidebar). herdr's terminal approach is absorbed, not its
  workspace model.
- Sidebar details are decided with the other interfaces.

## Crates

- `workit-core` is the functional core: the state and the rules for changing it. It does
  no IO; its dependencies leave it no database, process or terminal, and ast-grep keeps
  it off `std`'s IO.
  - The state holds only the facts rules decide on: a Work's status, project and
    relations, and the workspaces, sandboxes and sessions. A Work's title, created date
    and body are for people; no rule reads them, so they stay out of the core.
  - An action is a function in the module of what it changes (`project`, `work`,
    `workspace`, which also holds sandboxes and sessions): it changes a `&mut State` or
    refuses with a message for a person, and a refused state is thrown away.
- `workit-server` is the shell around it. A request reads the state in an immediate
  transaction, runs the action on a copy, and writes only the rows that differ. The disk
  and the sandboxes follow the same difference: a new project is cloned, a new workspace
  gets a worktree, a new sandbox starts, before the commit; a closed sandbox ends after
  it. A refusal or a failure throws the copy away, rolls back and ends what it started.
  - Works' versions sit in their own tables beside the state; the latest holds a Work's
    text. A request reads none of them; `new` and `edit` add the one they carry in the
    same transaction, and `show`, `list` and `history` read them directly, since they
    decide nothing.
- `workit-protocol` holds the messages clients and the server exchange over the socket,
  and how they are framed. A client needs nothing else from workit.
- `workit-cli` is the `workit` binary. As a client it sends the command line over the
  socket; `workit server` runs `workit-server`'s `serve` with the CLI's command handler,
  so parsing, the ticket text and output stay in the CLI while they run in the server.
  Rules between crates are checked by cargo-deny.
