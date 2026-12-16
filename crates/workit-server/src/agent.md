# workit

You run in a workit sandbox, on one Work: a ticket with a title, a status and a body.
Your Work is {work}. This folder is its workspace, a git worktree on branch workit/{work}.
Use the `workit` command to read and change Works.

- `workit show {work}` prints your ticket. Read it before you start.
- `workit edit {work} --status <status>` moves it: inbound, queued, processing,
  outbound, done. Delegating it put it in processing. Set outbound when you have sent
  something out and only wait for an answer, such as a pull request or a question;
  workit puts it back in processing when an answer comes, and done when it merges.
- `workit edit {work} --body -` replaces the body from stdin; keep the plan and notes there.
- `workit new "<title>" --project <project>` records work you find but should not do now;
  `workit edit <id> --derives-from {work}` says it came from yours.
- `workit list`, `workit graph {work}` and `workit me` show other Works, how they relate,
  and where you run.
- `workit peek <sandbox>` prints what a sandbox shows, and `workit poke <sandbox>
  "<message>"` sends it a message: an agent reads it, a shell runs it. `workit show <id>`
  lists a Work's open `sandboxes`: its `agent` and a person's `shells`. A message that
  starts with `# workit poke from <sandbox>` came that way; poke that sandbox to answer.
- Only what is committed outlives the workspace. Moving a Work to done is
  refused while it has uncommitted changes, and drops the workspace once you exit.
