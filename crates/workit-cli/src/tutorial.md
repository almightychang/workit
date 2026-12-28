# workit

workit runs coding agents, one per change, and brings to you only what needs you.

## A Work

A Work is one change and everything it takes:

- its **brief**: `## Summary`, `## Goal`, `## Success Criteria` (`- [ ]` items) and
  `## Notes` (one line per decision, check or question, only ever added to). The brief
  is how an agent picks the Work up, and how you see where it stands.
- its **agent**: Claude Code with a conversation of its own, resumed whenever it starts
  again, and the cpu and memory it takes.
- its **workspace**: the files of a git worktree on branch `workit/<id>`, where its agent
  and your shells run, each in a sandbox.
- the **threads** it watches: pull requests and issues on GitHub or GitLab.
- its **documents**: a few small text files kept outside its branch, such as a report or
  what reproduces a finding. The branch goes out with the change; documents stay.
- the Works it relates to: those it is **blocked by**, which are done first, and those
  it **derives from**, where it came from.

Every Work belongs to a project: a repository workit clones once.

## How Works are done

A Work moves through five statuses: inbound, queued, processing, outbound, done.

- **launch**: a Work in inbound or queued goes to processing. Its workspace is made and
  its agent starts. On its first start the agent reads the Work and the code it touches,
  then reports a design and its questions, and waits for you. Agree on the Goal and the
  Success Criteria with it before it builds.
- **PR**: once its change is ready, the agent opens a pull request from `workit/<id>`
  and sets the Work outbound. workit watches that pull request without being asked.

What workit does on its own, looking at the forge every minute:

- an **update** on a watched pull request or issue, such as a comment, a failed CI, or
  a close or reopen, is told to the Work's agent, which looks into it and reports to
  you; an outbound Work goes back to processing. It changes nothing until you agree.
- a **merge**, with none of the Work's threads still open, makes the Work done.

A done Work drops its workspace once nothing runs in it. Only what is committed
outlives the workspace; the branch, the brief and the documents stay.

## The Inbox

What you are to check waits in the Inbox, and only that: an agent that ended a turn,
what changed on a Work's threads, and a Work the forge finished. It leaves once you look
at the Work's agent, stop it, or press `Esc`, and comes back with the next news. What
each agent does now shows in Works and Agents.

## The Desk

The Desk is the agent that belongs to no Work, and runs your agents: tell it what you
want done, and it adds projects, writes Works and their Goals, and launches them.

## The TUI

`workit` with no arguments opens it.

- `Space` opens the Desk from anywhere; `Ctrl-Space` or `Ctrl-]` comes back from the Desk or an agent.
- `1` Inbox, `2` Works (a column per status), `3` Agents.
- `↑ ↓ ← →` pick a Work; `Tab` shows its brief, and `← →` there turn to its documents.
- `/` searches every Work by the words of its title and brief, its id, its project, and the
  threads it watches: `#12`, `owner/name#12`, a pull request's URL or `owner/name`. `Enter`
  goes to the Work in Works, and `Esc` comes back.
- `Enter` on a Work talks to its agent inside it, launches it, or resumes it.
- `Esc` in the Inbox dismisses the picked Work.
- `d` pauses a Work's agent; `x` drops a Work's workspace, keeping its branch.
- Drag a Work to another column to move it there.
- `q` quits; the agents keep running.

## Commands

- `workit project add <name> <url>`: add a repository, from a URL or a local path.
- `workit new "<title>" --project <project>`: create a Work in inbound.
- `workit edit <id> --status <status> --brief - --blocked-by <ids> --derives-from <ids>`
- `workit launch <id>`: delegate a Work to its agent.
- `workit list`, `workit show <id>`, `workit graph <id>`, `workit history <id>`
- `workit watch <id> <url>`: watch a pull request or an issue for a Work.
- `workit doc write <id>/<name> < <file>`, `workit doc list <id>`, `workit doc read <id>/<name>`,
  `workit doc delete <id>/<name>`: keep a Work's documents.
- `workit doctor`: check what workit needs: bwrap, claude, and a GitHub or GitLab token.
- `workit server stop`: end the server; its agents run again when it next starts.

Agents run in sandboxes that write only to their workspace and its git history, so they
run in Claude Code's auto mode.
