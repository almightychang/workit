// A Work is the unit workit manages: a ticket, a workspace on disk,
// sandboxes opened in that workspace, and the agent sessions that run in
// them. One server owns all of it and handles one request at a time.
//
//   Project    add: a repository workit clones once; a Work belongs to at
//              most one, and only a Work in a project gets a workspace.
//              Like a workspace, its clone follows the database
//   Work       createWork, apply: the server's database holds the ticket;
//              agents change it only through `apply`. Open statuses move
//              freely; Done finishes a Work; reopening is the only
//              way back
//   Workspace  a worktree of the Work's project, with scratch
//              and cache, in one folder at a path fixed for the Work; while
//              it exists the Work is Active and stays in its project.
//              Only what is committed survives it: releasing keeps the
//              branch and drops everything else. The folder follows the
//              database: workit removes the folders of Works that are not
//              Active when it starts and before it makes a new one
//   Sandbox    confinement that runs one program, an agent or a person's
//              shell, and closes when that program ends. Only the server
//              opens and closes sandboxes; people interact with one to watch
//              and type, as to a herdr pane
//   Agent      a Work's agent or the Desk. Each has one conversation: the
//              first launch starts it, later ones resume it. It runs in a
//              sandbox of its own, one at a time. A Work's agent runs in its
//              workspace, and while it runs, only requests from inside the
//              Work's sandboxes may change the ticket. The Desk belongs to
//              no Work: a person's agent for creating, moving and
//              delegating Works, whose requests count as from outside.
//              An agent keeps its own transcript outside the workspace;
//              whether a resume finds it is the agent's business
//   Shell      a person's shell in a Work's workspace; a Work may have many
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
  type Project = NoProject | In(ProjectName)
  type SandboxId = str
  type SessionId = str
  type Status = Inbound | Queued | Processing | Outbound | Done
  type Agent = AgentOf(Id) | Desk
  type Actor = Outside | Inside(SandboxId)

  pure val IDS = Set("a", "b", "c")
  pure val PROJECT_NAMES = Set("p", "q")
  pure val SANDBOX_IDS = Set("x1", "x2", "x3")
  pure val SESSION_IDS = Set("s1", "s2", "s3")
  pure val STATUSES = Set(Inbound, Queued, Processing, Outbound, Done)
  pure val AGENTS = IDS.map(w => AgentOf(w)).union(Set(Desk))

  pure def isFinished(s: Status): bool = s == Done
  pure def restrict(m: a -> b, ks: Set[a]): a -> b = ks.mapBy(k => m.get(k))

  // The server's database.
  type Db = {
    projects: Set[ProjectName],
    works: Id -> Status,
    projectOf: Id -> Project,
    sessions: Agent -> SessionId,     // each agent's conversation, once started
  }

  // What exists on disk and in the host.
  type Host = {
    workspaces: Set[Id],              // Active Works
    running: Agent -> SandboxId,      // agents that run, and the sandbox each runs in
    shells: SandboxId -> Id,          // a person's shells, and the Work each is open in
  }

  var db: Db
  var host: Host

  // ---- reading the state ----

  pure def sandboxes(h: Host): Set[SandboxId] =
    h.running.keys().map(a => h.running.get(a)).union(h.shells.keys())

  // The Works whose sandbox x is: none for the Desk's, or one not open.
  pure def worksOf(h: Host, x: SandboxId): Set[Id] = IDS.filter(w => or {
    AgentOf(w).in(h.running.keys()) and h.running.get(AgentOf(w)) == x,
    x.in(h.shells.keys()) and h.shells.get(x) == w,
  })

  pure def isIdle(h: Host, a: Agent): bool = not(a.in(h.running.keys()))
  pure def isInside(h: Host, actor: Actor, w: Id): bool = match actor {
    | Outside => false
    | Inside(x) => w.in(worksOf(h, x))
  }

  val active = host.workspaces

  def isKnown(p: Project): bool = match p {
    | NoProject => true
    | In(name) => name.in(db.projects)
  }

  // Only the Work's own sandboxes may change a ticket while its agent runs.
  def canApply(actor: Actor, w: Id): bool = isIdle(host, AgentOf(w)) or isInside(host, actor, w)

  def canCreateWorkspace(w: Id): bool = and {
    w.in(db.works.keys()),
    db.projectOf.get(w) != NoProject,
    not(isFinished(db.works.get(w))),
    not(w.in(active)),
  }

  def hasWorkspace(w: Id): bool = w.in(active) or canCreateWorkspace(w)

  def isFree(x: SandboxId): bool = not(x.in(sandboxes(host)))

  // ---- changing the host ----

  // Closing sandboxes ends the programs inside them.
  pure def closing(h: Host, xs: Set[SandboxId]): Host = { ...h,
    running: restrict(h.running, h.running.keys().filter(a => not(h.running.get(a).in(xs)))),
    shells: restrict(h.shells, h.shells.keys().exclude(xs)),
  }

  pure def shellsOf(h: Host, w: Id): Set[SandboxId] = h.shells.keys().filter(x => h.shells.get(x) == w)

  // A program running in a Work's workspace keeps it from release.
  pure def isHeld(h: Host, w: Id): bool = AgentOf(w).in(h.running.keys()) or shellsOf(h, w) != Set()

  // A finished Work that nothing holds is released at once.
  pure def settled(d: Db, h: Host, w: Id): Host =
    if (w.in(h.workspaces) and isFinished(d.works.get(w)) and not(isHeld(h, w)))
      { ...h, workspaces: h.workspaces.exclude(Set(w)) }
    else h

  pure def settledAll(d: Db, h: Host, ws: Set[Id]): Host = ws.fold(h, (acc, w) => settled(d, acc, w))

  action become(d: Db, h: Host): bool = all {
    db' = d,
    host' = h,
  }

  // ---- properties ----

  // A running agent has a conversation to resume later.
  val runningIsRecorded = host.running.keys().subseteq(db.sessions.keys())

  // No two agents resume the same conversation.
  val sessionsAreTheirOwn =
    db.sessions.keys().forall(a => db.sessions.keys().forall(b => db.sessions.get(a) == db.sessions.get(b) implies a == b))

  // Every sandbox runs one program.
  val sandboxesAreTheirOwn = sandboxes(host).size() == host.running.keys().size() + host.shells.keys().size()

  // A finished Work keeps its workspace only while a program runs in it.
  val finishedIsReleased = active.forall(w => isFinished(db.works.get(w)) implies isHeld(host, w))

  // Every workspace is a worktree of a project workit has cloned.
  val activeHasProject = active.forall(w => db.projectOf.get(w) != NoProject and isKnown(db.projectOf.get(w)))
  val projectsAreKnown = db.works.keys().forall(w => isKnown(db.projectOf.get(w)))

  // Releasing never pulls a workspace from under a program running in it.
  val sandboxInsideWorkspace = and {
    host.running.keys().forall(a => match a { | AgentOf(w) => w.in(active) | Desk => true }),
    host.shells.keys().forall(x => host.shells.get(x).in(active)),
  }

  action init = all {
    db' = { projects: Set(), works: Map(), projectOf: Map(), sessions: Map() },
    host' = { workspaces: Set(), running: Map(), shells: Map() },
  }

  // ---- Project ----

  action addProject(p: ProjectName): bool = all {
    not(p.in(db.projects)),
    become({ ...db, projects: db.projects.union(Set(p)) }, host),
  }

  // ---- Work ----

  action createWork(w: Id, p: Project): bool = all {
    not(w.in(db.works.keys())),
    isKnown(p),
    become({ ...db, works: db.works.put(w, Inbound), projectOf: db.projectOf.put(w, p) }, host),
  }

  action createWorkRefused(w: Id, p: Project): bool = all {
    not(w.in(db.works.keys())),
    not(isKnown(p)),
    become(db, host),
  }

  // Open statuses move freely and may finish; a finished Work only reopens.
  def accepts(actor: Actor, w: Id, s: Status): bool = and {
    not(isFinished(db.works.get(w))) or not(isFinished(s)),
    canApply(actor, w),
  }

  action apply(actor: Actor, w: Id, s: Status): bool = all {
    w.in(db.works.keys()),
    accepts(actor, w, s),
    val d = { ...db, works: db.works.set(w, s) }
    become(d, settled(d, host, w)),
  }

  action applyRefused(actor: Actor, w: Id, s: Status): bool = all {
    w.in(db.works.keys()),
    not(accepts(actor, w, s)),
    become(db, host),
  }

  // A Work moves to another project only while it has no workspace, and a
  // finished one not until it reopens.
  def canMove(actor: Actor, w: Id, p: Project): bool = and {
    canApply(actor, w),
    not(isFinished(db.works.get(w))),
    isKnown(p),
    p == db.projectOf.get(w) or not(w.in(active)),
  }

  action moveTo(actor: Actor, w: Id, p: Project): bool = all {
    w.in(db.works.keys()),
    canMove(actor, w, p),
    become({ ...db, projectOf: db.projectOf.set(w, p) }, host),
  }

  action moveRefused(actor: Actor, w: Id, p: Project): bool = all {
    w.in(db.works.keys()),
    not(canMove(actor, w, p)),
    become(db, host),
  }

  // Frees a Work's disk before it is finished, closing its shells; whoever
  // asks commits first.
  def canRelease(w: Id): bool = w.in(active) and isIdle(host, AgentOf(w))

  action release(w: Id): bool = all {
    canRelease(w),
    val h = closing(host, shellsOf(host, w))
    become(db, { ...h, workspaces: h.workspaces.exclude(Set(w)) }),
  }

  action releaseRefused(w: Id): bool = all {
    w.in(db.works.keys()),
    not(canRelease(w)),
    become(db, host),
  }

  // ---- Shell ----

  def canOpenShell(w: Id, x: SandboxId): bool = and {
    hasWorkspace(w),
    isFree(x),
  }

  action openShell(x: SandboxId, w: Id): bool = all {
    canOpenShell(w, x),
    become(db, { ...host, workspaces: host.workspaces.union(Set(w)), shells: host.shells.put(x, w) }),
  }

  action openShellRefused(x: SandboxId, w: Id): bool = all {
    w.in(db.works.keys()),
    not(canOpenShell(w, x)),
    become(db, host),
  }

  // ---- Agent ----

  def isUnused(s: SessionId): bool = db.sessions.keys().forall(a => db.sessions.get(a) != s)

  // Runs the agent in sandbox x: it resumes its conversation, or starts one
  // as s, a new session id, the first time.
  def canLaunch(a: Agent, x: SandboxId, s: SessionId): bool = and {
    match a { | AgentOf(w) => hasWorkspace(w) | Desk => true },
    isIdle(host, a),
    isFree(x),
    a.in(db.sessions.keys()) or isUnused(s),
  }

  // Delegating a Work not yet under way puts it in processing.
  action launch(a: Agent, x: SandboxId, s: SessionId): bool = all {
    canLaunch(a, x, s),
    val sessions = if (a.in(db.sessions.keys())) db.sessions else db.sessions.put(a, s)
    val workspaces = match a { | AgentOf(w) => host.workspaces.union(Set(w)) | Desk => host.workspaces }
    val works = match a {
      | AgentOf(w) => if (Set(Inbound, Queued).contains(db.works.get(w))) db.works.set(w, Processing) else db.works
      | Desk => db.works
    }
    become({ ...db, sessions: sessions, works: works }, { ...host, workspaces: workspaces, running: host.running.put(a, x) }),
  }

  action launchRefused(a: Agent, x: SandboxId, s: SessionId): bool = all {
    match a { | AgentOf(w) => w.in(db.works.keys()) | Desk => true },
    not(canLaunch(a, x, s)),
    become(db, host),
  }

  // ---- what happens around the server ----

  // A person stops the agent: its sandbox closes, and a Work's shells too.
  action stop(a: Agent): bool = all {
    a.in(host.running.keys()),
    val x = host.running.get(a)
    val shells = match a { | AgentOf(w) => shellsOf(host, w) | Desk => Set() }
    become(db, settledAll(db, closing(host, shells.union(Set(x))), worksOf(host, x))),
  }

  action stopRefused(a: Agent): bool = all {
    not(a.in(host.running.keys())),
    become(db, host),
  }

  // The program ends, and its sandbox closes with it.
  action closeSandbox(x: SandboxId): bool = all {
    x.in(sandboxes(host)),
    become(db, settledAll(db, closing(host, Set(x)), worksOf(host, x))),
  }

  // The host dies and the server comes back: every agent that was running
  // runs again, resuming its session, and every shell is gone. The spec
  // keeps each agent's sandbox id; the server may give it a new one.
  action restart = become(db, settledAll(db, { ...host, shells: Map() }, db.works.keys()))

  // ---- steps ----

  action step = {
    nondet w = IDS.oneOf()
    nondet a = AGENTS.oneOf()
    nondet name = PROJECT_NAMES.oneOf()
    nondet project = Set(NoProject, In(name)).oneOf()
    nondet x = SANDBOX_IDS.oneOf()
    nondet s = SESSION_IDS.oneOf()
    nondet status = STATUSES.oneOf()
    nondet actor = Set(Outside, Inside(x)).oneOf()
    any {
      addProject(name),
      createWork(w, project), createWorkRefused(w, project),
      apply(actor, w, status), applyRefused(actor, w, status),
      moveTo(actor, w, project), moveRefused(actor, w, project),
      release(w), releaseRefused(w),
      openShell(x, w), openShellRefused(x, w),
      launch(a, x, s), launchRefused(a, x, s),
      stop(a), stopRefused(a),
      closeSandbox(x),
      restart,
    }
  }

  // ---- scenarios ----

  run stoppingAWorksAgentClosesItsShellsTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch(AgentOf("a"), "x1", "s1"))
      .then(openShell("x2", "a"))
      .then(stop(AgentOf("a")))
      .expect(host.shells == Map() and not(AgentOf("a").in(host.running.keys())) and active == Set("a"))

  run launchResumesTheWorksConversationTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch(AgentOf("a"), "x1", "s1"))
      .expect(active == Set("a") and host.running.get(AgentOf("a")) == "x1" and db.sessions.get(AgentOf("a")) == "s1")
      .then(closeSandbox("x1"))
      .expect(sandboxes(host) == Set())
      .then(launch(AgentOf("a"), "x2", "s2"))
      .expect(host.running.get(AgentOf("a")) == "x2" and db.sessions.get(AgentOf("a")) == "s1")

  run runningAgentLocksTheTicketTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch(AgentOf("a"), "x1", "s1"))
      .then(openShell("x2", "a"))
      .expect(not(canApply(Outside, "a")) and canApply(Inside("x1"), "a") and canApply(Inside("x2"), "a"))
      .then(closeSandbox("x1"))
      .expect(canApply(Outside, "a"))

  run doneByTheAgentReleasesWhenItExitsTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch(AgentOf("a"), "x1", "s1"))
      .then(apply(Inside("x1"), "a", Done))
      .expect(active == Set("a"))
      .then(closeSandbox("x1"))
      .expect(sandboxes(host) == Set() and active == Set() and db.sessions.get(AgentOf("a")) == "s1")

  run releasedWorkResumesAfterReopenTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch(AgentOf("a"), "x1", "s1"))
      .then(apply(Inside("x1"), "a", Done)).then(closeSandbox("x1"))
      .then(apply(Outside, "a", Processing))
      .then(launch(AgentOf("a"), "x2", "s9"))
      .expect(active == Set("a") and host.running.get(AgentOf("a")) == "x2")

  run aShellHoldsAFinishedWorkUntilItClosesTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(openShell("x1", "a"))
      .then(apply(Outside, "a", Done))
      .expect(active == Set("a") and sandboxes(host) == Set("x1"))
      .then(closeSandbox("x1"))
      .expect(active == Set())

  run releaseClosesEveryShellButWaitsForTheAgentTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(createWork("b", In("p")))
      .then(openShell("x1", "a")).then(openShell("x2", "a")).then(openShell("x3", "b"))
      .then(launch(AgentOf("a"), "x4", "s1"))
      .expect(not(canRelease("a")))
      .then(closeSandbox("x4")).then(release("a"))
      .expect(active == Set("b") and sandboxes(host) == Set("x3"))

  run rebootResumesWhatWasRunningTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(createWork("b", In("p")))
      .then(launch(AgentOf("a"), "x1", "s1")).then(launch(AgentOf("b"), "x2", "s2"))
      .then(closeSandbox("x2")).then(openShell("x3", "b")).then(restart)
      .expect(host.running.keys() == Set(AgentOf("a")) and sandboxes(host) == Set("x1"))

  run rebootKeepsAFinishedWorkForItsSessionTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch(AgentOf("a"), "x1", "s1"))
      .then(apply(Inside("x1"), "a", Done)).then(restart)
      .expect(active == Set("a") and host.running.get(AgentOf("a")) == "x1")
      .then(closeSandbox("x1"))
      .expect(active == Set())

  run workspaceNeedsAProjectTest =
    init.then(addProject("p")).then(createWork("a", NoProject))
      .expect(not(canCreateWorkspace("a")))
      .then(moveTo(Outside, "a", In("p"))).then(openShell("x1", "a"))
      .expect(not(canMove(Outside, "a", NoProject)) and not(canMove(Outside, "a", In("q"))))

  run releasedUnfinishedWorkResumesTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch(AgentOf("a"), "x1", "s1"))
      .expect(not(canRelease("a")))
      .then(closeSandbox("x1")).then(release("a"))
      .expect(active == Set() and db.works.get("a") == Processing)
      .then(launch(AgentOf("a"), "x2", "s9"))
      .expect(active == Set("a"))

  run finishedWorkGetsNoWorkspaceUntilReopenedTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(apply(Outside, "a", Done))
      .expect(not(canCreateWorkspace("a")))
      .then(apply(Outside, "a", Queued)).then(openShell("x1", "a"))
      .expect(active == Set("a"))

  run deskResumesItsConversationAndActsFromOutsideTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch(Desk, "x1", "s1"))
      .expect(not(canLaunch(AgentOf("a"), "x1", "s2")) and not(canLaunch(AgentOf("a"), "x2", "s1")))
      .then(launch(AgentOf("a"), "x2", "s2"))
      .expect(not(canApply(Inside("x1"), "a")) and active == Set("a"))
      .then(closeSandbox("x1")).then(launch(Desk, "x3", "s3"))
      .expect(db.sessions.get(Desk) == "s1" and host.running.get(Desk) == "x3")
      .then(restart)
      .expect(host.running.keys() == Set(Desk, AgentOf("a")))
}
