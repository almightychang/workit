// A Work is the unit workit manages: its brief, a workspace on disk,
// sandboxes opened in that workspace, and the agent sessions that run in
// them. One server owns all of it and handles one request at a time.
//
//   Project    add: a repository workit clones once; every Work belongs to
//              one. Like a workspace, its clone follows the database
//   Work       createWork, apply: the server's database holds the Work;
//              agents change it only through `apply`. Open statuses move
//              freely; Done finishes a Work; reopening is the only
//              way back
//   Workspace  a folder to work in, at a path fixed for it. Each Work has
//              one of its own: a worktree of its project. While its folder
//              is there the Work is Active and stays in its project. Only
//              what is committed survives the folder: releasing keeps the
//              branch and drops everything else. The folder follows the
//              database: workit removes the folders that are not open when
//              it starts and before it makes a new one
//   Desk       the workspace of no Work, always open: its agent creates,
//              moves and delegates Works for a person, and its requests
//              count as from outside
//   Sandbox    confinement for one program in one workspace, an agent or a
//              person's shell. A shell's closes when the shell ends; an
//              agent keeps its sandbox while it does not run, so the
//              sandbox's id is the agent's for good. Only the server opens
//              and closes sandboxes; people interact with one to watch and
//              type, as to a herdr pane. While a Work's agent runs, only
//              requests from inside its workspace may change the Work
//   Agent      one conversation: the first launch in a workspace begins it,
//              later ones resume it, on the account it began on: a person's
//              sign-in to a harness, the program that runs it. A workspace
//              has one agent and any number of shells. The agent keeps its
//              own transcript outside the workspace; whether a resume finds
//              it is the agent's business
//
// Workspaces, agents and sandboxes know nothing of Works: a Work knows its
// own workspace, and what is in that is its.
//
// What a person asks for connects them:
//
//   openShell  and launch make the Work's workspace if needed
//   release    a finished Work with nothing running in it loses its
//              workspace at once, and an agent may release an unfinished
//              one that its agent is not running in, closing its shells;
//              reopening brings it back and resumes where its branch left off
//   stop       a person stops an agent; a Work's shells close with it
//   restart    after a reboot every agent that was running runs again, and
//              the shells are gone
//
// The server tells which sandbox a request comes from, if any.
module work {
  type Id = str
  type ProjectName = str
  type SandboxId = str
  type SessionId = str
  type Account = str
  type Wish = Any | On(Account)       // the account a launch asks for
  type Workspace = str
  type Agent = { account: Account, session: SessionId, isRunning: bool }
  type Program = AgentOf(Agent) | Shell  // a shell runs as long as it is there
  type Sandbox = { workspace: Workspace, program: Program }
  type Status = Inbound | Queued | Processing | Outbound | Done
  type Actor = Outside | Inside(SandboxId)

  pure val IDS = Set("a", "b", "c")
  pure val PROJECT_NAMES = Set("p", "q")
  pure val SANDBOX_IDS = Set("x1", "x2", "x3", "x4")
  pure val SESSION_IDS = Set("s1", "s2", "s3")
  pure val ACCOUNTS = Set("claude", "work")
  pure val DEFAULT = "claude"
  pure val STATUSES = Set(Inbound, Queued, Processing, Outbound, Done)
  pure val DESK = "desk"

  pure def isFinished(s: Status): bool = s == Done
  pure def restrict(m: a -> b, ks: Set[a]): a -> b = ks.mapBy(k => m.get(k))

  // The server's database.
  type Db = {
    projects: Set[ProjectName],
    works: Id -> Status,
    projectOf: Id -> ProjectName,
    open: Set[Workspace],  // whose folder is there
    sandboxes: SandboxId -> Sandbox,
  }

  var db: Db

  // ---- reading the state ----

  // The spec calls a Work's workspace as the Work is; the server has it in
  // a folder called so.
  pure def workspaceOf(w: Id): Workspace = w

  pure def isAgent(x: Sandbox): bool = match x.program { | AgentOf(_) => true | Shell => false }

  pure def isRunning(x: Sandbox): bool = match x.program { | AgentOf(g) => g.isRunning | Shell => true }

  pure def runningIn(d: Db, k: Workspace): Set[SandboxId] =
    d.sandboxes.keys().filter(x => d.sandboxes.get(x).workspace == k and isRunning(d.sandboxes.get(x)))

  val running = db.sandboxes.keys().filter(x => isRunning(db.sandboxes.get(x)))

  // The sandbox of the workspace's agent, once begun.
  pure def agentsIn(d: Db, k: Workspace): Set[SandboxId] =
    d.sandboxes.keys().filter(x => d.sandboxes.get(x).workspace == k and isAgent(d.sandboxes.get(x)))

  pure def agentRuns(d: Db, k: Workspace): bool = agentsIn(d, k).intersect(runningIn(d, k)) != Set()

  pure def sessionsOf(x: Sandbox): Set[SessionId] = match x.program { | AgentOf(g) => Set(g.session) | Shell => Set() }

  pure def isInside(d: Db, actor: Actor, w: Id): bool = match actor {
    | Outside => false
    | Inside(x) => x.in(runningIn(d, workspaceOf(w)))
  }

  val active = db.works.keys().filter(w => workspaceOf(w).in(db.open))

  def isKnown(p: ProjectName): bool = p.in(db.projects)

  // Only the Work's own sandboxes may change it while its agent runs.
  def canApply(actor: Actor, w: Id): bool = not(agentRuns(db, workspaceOf(w))) or isInside(db, actor, w)

  def canOpen(w: Id): bool = and {
    w.in(db.works.keys()),
    not(isFinished(db.works.get(w))),
    not(w.in(active)),
  }

  def isOpenOrCanOpen(w: Id): bool = w.in(active) or canOpen(w)

  def isFree(x: SandboxId): bool = not(x.in(db.sandboxes.keys()))

  // ---- changing what is open and what runs ----

  // Ends the programs in these sandboxes: an agent's sandbox stays, a
  // shell's goes.
  pure def ending(d: Db, xs: Set[SandboxId]): Db = {
    val kept = restrict(d.sandboxes, d.sandboxes.keys().filter(x => not(x.in(xs)) or isAgent(d.sandboxes.get(x))))
    { ...d, sandboxes: kept.keys().mapBy(x => if (x.in(xs)) turned(kept.get(x), false) else kept.get(x)) }
  }

  // An agent runs from now on, or not.
  pure def turned(x: Sandbox, isRunning: bool): Sandbox = match x.program {
    | AgentOf(g) => { ...x, program: AgentOf({ ...g, isRunning: isRunning }) }
    | Shell => x
  }

  // A finished Work is released once nothing runs in its workspace.
  pure def settled(d: Db, w: Id): Db = {
    val k = workspaceOf(w)
    if (isFinished(d.works.get(w)) and runningIn(d, k) == Set()) { ...d, open: d.open.exclude(Set(k)) } else d
  }

  // Settles the Work whose workspace it is; the Desk's is no Work's.
  pure def settledIn(d: Db, k: Workspace): Db =
    d.works.keys().filter(w => workspaceOf(w) == k).fold(d, (e, w) => settled(e, w))

  action become(d: Db): bool = db' = d

  // ---- properties ----

  val agentsAreAlone = db.sandboxes.keys().forall(x => agentsIn(db, db.sandboxes.get(x).workspace).size() <= 1)

  // No two agents resume the same conversation.
  val sessionsAreTheirOwn = db.sandboxes.keys().forall(x => db.sandboxes.keys().forall(y =>
    sessionsOf(db.sandboxes.get(x)).intersect(sessionsOf(db.sandboxes.get(y))) == Set() or x == y))

  val deskIsOpen = DESK.in(db.open)

  // A finished Work keeps its folder only while a program runs in it.
  val finishedIsReleased = active.forall(w => isFinished(db.works.get(w)) implies runningIn(db, workspaceOf(w)) != Set())

  // Every Work, and so every workspace, is in a project workit has cloned.
  val projectsAreKnown = db.works.keys().forall(w => isKnown(db.projectOf.get(w)))

  // Releasing never pulls a folder from under a program running in it.
  val sandboxInsideWorkspace = db.sandboxes.keys().forall(x => isRunning(db.sandboxes.get(x)) implies db.sandboxes.get(x).workspace.in(db.open))

  action init = db' = {
    projects: Set(), works: Map(), projectOf: Map(), open: Set(DESK), sandboxes: Map(),
  }

  // ---- Project ----

  action addProject(p: ProjectName): bool = all {
    not(p.in(db.projects)),
    become({ ...db, projects: db.projects.union(Set(p)) }),
  }

  // ---- Work ----

  action createWork(w: Id, p: ProjectName): bool = all {
    not(w.in(db.works.keys())),
    isKnown(p),
    become({ ...db, works: db.works.put(w, Inbound), projectOf: db.projectOf.put(w, p) }),
  }

  action createWorkRefused(w: Id, p: ProjectName): bool = all {
    not(w.in(db.works.keys())),
    not(isKnown(p)),
    become(db),
  }

  // Open statuses move freely and may finish; a finished Work only reopens.
  def accepts(actor: Actor, w: Id, s: Status): bool = and {
    not(isFinished(db.works.get(w))) or not(isFinished(s)),
    canApply(actor, w),
  }

  action apply(actor: Actor, w: Id, s: Status): bool = all {
    w.in(db.works.keys()),
    accepts(actor, w, s),
    become(settled({ ...db, works: db.works.set(w, s) }, w)),
  }

  action applyRefused(actor: Actor, w: Id, s: Status): bool = all {
    w.in(db.works.keys()),
    not(accepts(actor, w, s)),
    become(db),
  }

  // A Work moves to another project only while it has no workspace, and a
  // finished one not until it reopens.
  def canMove(actor: Actor, w: Id, p: ProjectName): bool = and {
    canApply(actor, w),
    not(isFinished(db.works.get(w))),
    isKnown(p),
    p == db.projectOf.get(w) or not(w.in(active)),
  }

  action moveTo(actor: Actor, w: Id, p: ProjectName): bool = all {
    w.in(db.works.keys()),
    canMove(actor, w, p),
    become({ ...db, projectOf: db.projectOf.set(w, p) }),
  }

  action moveRefused(actor: Actor, w: Id, p: ProjectName): bool = all {
    w.in(db.works.keys()),
    not(canMove(actor, w, p)),
    become(db),
  }

  // Frees a Work's disk before it is finished, closing its shells; whoever
  // asks commits first.
  def canRelease(w: Id): bool = w.in(active) and not(agentRuns(db, workspaceOf(w)))

  action release(w: Id): bool = all {
    canRelease(w),
    val d = ending(db, runningIn(db, workspaceOf(w)))
    become({ ...d, open: d.open.exclude(Set(workspaceOf(w))) }),
  }

  action releaseRefused(w: Id): bool = all {
    w.in(db.works.keys()),
    not(canRelease(w)),
    become(db),
  }

  // ---- Shell ----

  def canOpenShell(w: Id, x: SandboxId): bool = and {
    isOpenOrCanOpen(w),
    isFree(x),
  }

  action openShell(x: SandboxId, w: Id): bool = all {
    canOpenShell(w, x),
    val k = workspaceOf(w)
    become({ ...db, open: db.open.union(Set(k)), sandboxes: db.sandboxes.put(x, { workspace: k, program: Shell }) }),
  }

  action openShellRefused(x: SandboxId, w: Id): bool = all {
    w.in(db.works.keys()),
    not(canOpenShell(w, x)),
    become(db),
  }

  // ---- Agent ----

  def sessionsIn(k: Workspace): Set[SessionId] = agentsIn(db, k).map(x => sessionsOf(db.sandboxes.get(x))).flatten()

  def isUnused(s: SessionId): bool = db.sandboxes.keys().forall(x => sessionsOf(db.sandboxes.get(x)) != Set(s))

  // A conversation stays on the account it began on.
  pure def isWhereHeld(x: Sandbox, wish: Wish): bool = match wish {
    | Any => true
    | On(account) => match x.program { | AgentOf(g) => g.account == account | Shell => true }
  }

  // The workspace's agent resumes its conversation, or begins in sandbox x
  // with s, a new session id, on the account wished for.
  def canRun(k: Workspace, x: SandboxId, s: SessionId, wish: Wish): bool = and {
    not(agentRuns(db, k)),
    if (agentsIn(db, k) == Set()) isFree(x) and isUnused(s)
    else agentsIn(db, k).forall(y => isWhereHeld(db.sandboxes.get(y), wish)),
  }

  pure def withAgentRun(d: Db, k: Workspace, x: SandboxId, s: SessionId, wish: Wish): Db = {
    val account = match wish { | Any => DEFAULT | On(asked) => asked }
    val fresh = { workspace: k, program: AgentOf({ account: account, session: s, isRunning: true }) }
    if (agentsIn(d, k) == Set()) { ...d, sandboxes: d.sandboxes.put(x, fresh) }
    else { ...d, sandboxes: agentsIn(d, k).fold(d.sandboxes, (xs, y) => xs.set(y, turned(xs.get(y), true))) }
  }

  def canLaunch(w: Id, x: SandboxId, s: SessionId, wish: Wish): bool = isOpenOrCanOpen(w) and canRun(workspaceOf(w), x, s, wish)

  // Delegating a Work not yet under way puts it in processing.
  action launch(w: Id, x: SandboxId, s: SessionId, wish: Wish): bool = all {
    canLaunch(w, x, s, wish),
    val works = if (Set(Inbound, Queued).contains(db.works.get(w))) db.works.set(w, Processing) else db.works
    val d = { ...db, works: works, open: db.open.union(Set(workspaceOf(w))) }
    become(withAgentRun(d, workspaceOf(w), x, s, wish)),
  }

  action launchRefused(w: Id, x: SandboxId, s: SessionId, wish: Wish): bool = all {
    w.in(db.works.keys()),
    not(canLaunch(w, x, s, wish)),
    become(db),
  }

  action launchDesk(x: SandboxId, s: SessionId): bool = all {
    canRun(DESK, x, s, Any),
    become(withAgentRun(db, DESK, x, s, Any)),
  }

  action launchDeskRefused(x: SandboxId, s: SessionId): bool = all {
    not(canRun(DESK, x, s, Any)),
    become(db),
  }

  // A person stops the Work's agent, and whatever else runs in its
  // workspace.
  action stop(w: Id): bool = all {
    agentRuns(db, workspaceOf(w)),
    become(settled(ending(db, runningIn(db, workspaceOf(w))), w)),
  }

  action stopRefused(w: Id): bool = all {
    not(agentRuns(db, workspaceOf(w))),
    become(db),
  }

  // ---- what happens around the server ----

  // The sandbox's program ends.
  action exit(x: SandboxId): bool = all {
    x.in(db.sandboxes.keys()),
    isRunning(db.sandboxes.get(x)),
    become(settledIn(ending(db, Set(x)), db.sandboxes.get(x).workspace)),
  }

  // The host dies and the server comes back: every agent that was running
  // runs again in its own sandbox, resuming its session, and every shell is
  // gone. Those lost, whose account is no longer there, stay off.
  action restart(lost: Set[SandboxId]): bool = {
    val shells = db.sandboxes.keys().filter(x => not(isAgent(db.sandboxes.get(x))))
    become(db.works.keys().fold(ending(db, shells.union(lost)), (d, w) => settled(d, w)))
  }

  // ---- steps ----

  action step = {
    nondet w = IDS.oneOf()
    nondet name = PROJECT_NAMES.oneOf()
    nondet x = SANDBOX_IDS.oneOf()
    nondet s = SESSION_IDS.oneOf()
    nondet status = STATUSES.oneOf()
    nondet wish = Set(Any).union(ACCOUNTS.map(k => On(k))).oneOf()
    nondet lost = db.sandboxes.keys().powerset().oneOf()
    nondet actor = Set(Outside, Inside(x)).oneOf()
    any {
      addProject(name),
      createWork(w, name), createWorkRefused(w, name),
      apply(actor, w, status), applyRefused(actor, w, status),
      moveTo(actor, w, name), moveRefused(actor, w, name),
      release(w), releaseRefused(w),
      openShell(x, w), openShellRefused(x, w),
      launch(w, x, s, wish), launchRefused(w, x, s, wish),
      launchDesk(x, s), launchDeskRefused(x, s),
      stop(w), stopRefused(w),
      exit(x),
      restart(lost),
    }
  }

  // ---- scenarios ----

  run stoppingAWorksAgentClosesItsShellsTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", Any))
      .then(openShell("x2", "a"))
      .then(stop("a"))
      .expect(db.sandboxes.keys() == Set("x1") and running == Set() and active == Set("a"))

  run launchResumesTheWorksConversationTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", Any))
      .expect(active == Set("a") and running == Set("x1") and sessionsIn("a") == Set("s1"))
      .then(exit("x1"))
      .expect(running == Set())
      .then(launch("a", "x2", "s2", Any))
      .expect(running == Set("x1") and sessionsIn("a") == Set("s1"))

  run anAgentStaysOnTheAccountItStartedOnTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", On("work")))
      .then(exit("x1"))
      .expect(not(canLaunch("a", "x2", "s2", On("claude"))))
      .then(launch("a", "x2", "s2", Any))
      .expect(db.sandboxes == Map("x1" -> { workspace: "a", program: AgentOf({ account: "work", session: "s1", isRunning: true }) }))

  run runningAgentLocksTheWorkTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", Any))
      .then(openShell("x2", "a"))
      .expect(not(canApply(Outside, "a")) and canApply(Inside("x1"), "a") and canApply(Inside("x2"), "a"))
      .then(exit("x1"))
      .expect(canApply(Outside, "a"))

  run doneByTheAgentReleasesWhenItExitsTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", Any))
      .then(apply(Inside("x1"), "a", Done))
      .expect(active == Set("a"))
      .then(exit("x1"))
      .expect(running == Set() and active == Set() and sessionsIn("a") == Set("s1"))

  run releasedWorkResumesAfterReopenTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", Any))
      .then(apply(Inside("x1"), "a", Done)).then(exit("x1"))
      .then(apply(Outside, "a", Processing))
      .then(launch("a", "x2", "s9", Any))
      .expect(active == Set("a") and running == Set("x1"))

  run aShellHoldsAFinishedWorkUntilItClosesTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(openShell("x1", "a"))
      .then(apply(Outside, "a", Done))
      .expect(active == Set("a") and running == Set("x1"))
      .then(exit("x1"))
      .expect(active == Set())

  run releaseClosesEveryShellButWaitsForTheAgentTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(createWork("b", "p"))
      .then(openShell("x1", "a")).then(openShell("x2", "a")).then(openShell("x3", "b"))
      .then(launch("a", "x4", "s1", Any))
      .expect(not(canRelease("a")))
      .then(exit("x4")).then(release("a"))
      .expect(active == Set("b") and running == Set("x3"))

  run rebootResumesWhatWasRunningTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(createWork("b", "p"))
      .then(launch("a", "x1", "s1", Any)).then(launch("b", "x2", "s2", Any))
      .then(exit("x2")).then(openShell("x3", "b")).then(restart(Set()))
      .expect(running == Set("x1") and db.sandboxes.keys() == Set("x1", "x2"))

  run anAgentWhoseAccountIsGoneStaysOffAfterARebootTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", Any)).then(launchDesk("x2", "s2"))
      .then(restart(Set("x1")))
      .expect(running == Set("x2") and sessionsIn("a") == Set("s1"))

  run rebootKeepsAFinishedWorkForItsSessionTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", Any))
      .then(apply(Inside("x1"), "a", Done)).then(restart(Set()))
      .expect(active == Set("a") and running == Set("x1"))
      .then(exit("x1"))
      .expect(active == Set())

  run aWorkInAnUnknownProjectIsRefusedTest =
    init.then(addProject("p")).then(createWorkRefused("a", "q"))
      .then(createWork("a", "p")).then(openShell("x1", "a"))
      .expect(not(canMove(Outside, "a", "q")))

  run releasedUnfinishedWorkResumesTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launch("a", "x1", "s1", Any))
      .expect(not(canRelease("a")))
      .then(exit("x1")).then(release("a"))
      .expect(active == Set() and db.works.get("a") == Processing)
      .then(launch("a", "x2", "s9", Any))
      .expect(active == Set("a"))

  run finishedWorkGetsNoWorkspaceUntilReopenedTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(apply(Outside, "a", Done))
      .expect(not(canOpen("a")))
      .then(apply(Outside, "a", Queued)).then(openShell("x1", "a"))
      .expect(active == Set("a"))

  run deskResumesItsConversationAndActsFromOutsideTest =
    init.then(addProject("p")).then(createWork("a", "p")).then(launchDesk("x1", "s1"))
      .expect(not(canLaunch("a", "x1", "s2", Any)) and not(canLaunch("a", "x2", "s1", Any)))
      .then(launch("a", "x2", "s2", Any))
      .expect(not(canApply(Inside("x1"), "a")) and active == Set("a"))
      .then(exit("x1")).then(launchDesk("x3", "s3"))
      .expect(sessionsIn(DESK) == Set("s1") and running == Set("x1", "x2"))
      .then(restart(Set()))
      .expect(running == Set("x1", "x2"))
}
