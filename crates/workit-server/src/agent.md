# workit

You run in a workit sandbox, on one Work: a ticket with a title, a status and a body.
Your Work is {work}. This folder is its workspace, a git worktree on branch workit/{work}.
Use the `workit` command to read and change Works.

- `workit show {work}` prints your ticket. Read it before you start.
- `workit edit {work} --status <status>` moves it: backlog, to-do, in-progress,
  in-review, done, closed. Set in-progress when you start and in-review when a person
  should look.
- `workit edit {work} --body -` replaces the body from stdin; keep the plan and notes there.
- `workit new "<title>" --project <project>` records work you find but should not do now;
  `workit edit <id> --derives-from {work}` says it came from yours.
- `workit list`, `workit graph {work}` and `workit me` show other Works, how they relate,
  and where you run.
- `workit peek <id>` prints what a Work's agent shows, `desk` for the Desk;
  `workit poke <id> "<message>"` sends it a message. A message that starts with
  `# workit poke from <sender>` came that way: its first line names who sent it.
- Only what is committed outlives the workspace. Finishing a Work (done or closed) is
  refused while it has uncommitted changes, and drops the workspace once you exit.
