// A Work is the unit workit manages: a ticket, a workspace on disk,
// sandboxes opened in that workspace, and the agent sessions that run in
// them. One server owns all of it and handles one request at a time.
//
//   Project    add: a repository workit clones once; a Work belongs to at
//              most one, and only a Work in a project gets a workspace.
//              Like a workspace, its clone follows the database
//   Work       createWork, apply: the server's database holds the ticket;
//              agents change it only through `apply`. Open statuses move
//              freely; Done or Closed finish a Work; reopening is the only
//              way back
//   Workspace  a worktree of the Work's project, with scratch
//              and cache, in one folder at a path fixed for the Work; while
//              it exists the Work is Active and stays in its project.
//              Only what is committed survives it: releasing keeps the
//              branch and drops everything else. The folder follows the
//              database: workit removes the folders of Works that are not
//              Active when it starts and before it makes a new one
//   Sandbox    open, close: confinement that writes only to its Work's
//              workspace and runs one program, an agent session or a shell
//              for a person; it closes when that program ends. Only the
//              server opens and closes sandboxes; people attach to one to
//              watch and type, as to a herdr pane
//   Session    a Work's one agent conversation: the first launch starts it,
//              later ones resume it. Its agent runs in a sandbox of its own,
//              one at a time; while it runs, only requests from inside the
//              Work's sandboxes may change the ticket.
//              The agent keeps its own transcript outside the workspace;
//              whether a resume finds it is the agent's business
//   Desk       the one session that belongs to no Work: a person's agent for
//              creating, moving and delegating Works. Its sandbox is no
//              Work's, so its requests count as from outside; like a Work's
//              session it resumes on every later launch and after a restart
//
// What a person asks for connects them:
//
//   open       a shell, and launch, an agent, make the workspace if needed
//              and open a sandbox; launch runs the Work's agent in it
//   release    a finished Work with no sandbox open loses its workspace at
//              once, and an agent may release an unfinished one; reopening
//              brings it back and resumes where its branch left off
//   restart    after a reboot every agent that was running runs again, and
//              the shells are gone
//
// A request says which sandbox it comes from, if any, and the server believes
// it: the lock guards against mistakes, not against an agent that lies.
module work {
  type Id = str
  type ProjectName = str
  type Project = NoProject | In(ProjectName)
  type SandboxId = str
  type SessionId = str
  type Status = Backlog | ToDo | InProgress | InReview | Done | Closed
  type Actor = Outside | Inside(SandboxId)

  pure val IDS = Set("a", "b", "c")
  pure val PROJECT_NAMES = Set("p", "q")
  pure val SANDBOX_IDS = Set("x1", "x2", "x3")
  pure val SESSION_IDS = Set("s1", "s2", "s3")
  pure val STATUSES = Set(Backlog, ToDo, InProgress, InReview, Done, Closed)

  pure def isFinished(s: Status): bool = s == Done or s == Closed
  pure def restrict(m: a -> b, ks: Set[a]): a -> b = ks.mapBy(k => m.get(k))

  // The server's database.
  type Db = {
    projects: Set[ProjectName],
    works: Id -> Status,
    projectOf: Id -> Project,
    sessions: Id -> SessionId,        // each Work's agent conversation, once started
    desk: Set[SessionId],             // the Desk's conversation, once started: at most one
  }

  // What exists on disk and in the host.
  type Host = {
    workspaces: Set[Id],              // Active Works
    sandboxes: SandboxId -> Id,       // open sandboxes and the Work they belong to
    running: Id -> SandboxId,         // Works whose agent runs, and the sandbox it runs in
    desk: Set[SandboxId],             // the Desk's sandbox while it runs: at most one
  }

  var db: Db
  var host: Host

  // ---- reading the state ----

  pure def isIdle(h: Host, w: Id): bool = not(w.in(h.running.keys()))
  pure def sandboxesIn(h: Host, w: Id): Set[SandboxId] = h.sandboxes.keys().filter(x => h.sandboxes.get(x) == w)
  pure def isInside(h: Host, actor: Actor, w: Id): bool = match actor {
    | Outside => false
    | Inside(x) => x.in(h.sandboxes.keys()) and h.sandboxes.get(x) == w
  }

  val active = host.workspaces

  def isKnown(p: Project): bool = match p {
    | NoProject => true
    | In(name) => name.in(db.projects)
  }

  // Only the Work's own sandboxes may change a ticket while a session runs.
  def canApply(actor: Actor, w: Id): bool = isIdle(host, w) or isInside(host, actor, w)

  def canCreateWorkspace(w: Id): bool = and {
    w.in(db.works.keys()),
    db.projectOf.get(w) != NoProject,
    not(isFinished(db.works.get(w))),
    not(w.in(active)),
  }

  // ---- changing the host ----

  // Closing sandboxes ends the agents inside them.
  pure def closing(h: Host, xs: Set[SandboxId]): Host = { ...h,
    sandboxes: restrict(h.sandboxes, h.sandboxes.keys().exclude(xs)),
    running: restrict(h.running, h.running.keys().filter(w => not(h.running.get(w).in(xs)))),
  }

  // An open sandbox keeps a Work from release.
  pure def isHeld(h: Host, w: Id): bool = sandboxesIn(h, w) != Set()

  // A finished Work that nothing holds is released at once.
  pure def settled(d: Db, h: Host, w: Id): Host =
    if (w.in(h.workspaces) and isFinished(d.works.get(w)) and not(isHeld(h, w)))
      { ...h, workspaces: h.workspaces.exclude(Set(w)) }
    else h

  action become(d: Db, h: Host): bool = all {
    db' = d,
    host' = h,
  }

  // ---- properties ----

  // A running agent has a conversation to resume later.
  val runningIsRecorded = host.running.keys().subseteq(db.sessions.keys())

  // An agent runs in an open sandbox of its own Work.
  val agentInsideSandbox = host.running.keys().forall(w =>
    host.running.get(w).in(host.sandboxes.keys()) and host.sandboxes.get(host.running.get(w)) == w)

  // No two Works, nor a Work and the Desk, resume the same conversation.
  val sessionsAreTheirOwn = and {
    db.sessions.keys().forall(v => db.sessions.keys().forall(w => db.sessions.get(v) == db.sessions.get(w) implies v == w)),
    db.sessions.keys().forall(w => not(db.sessions.get(w).in(db.desk))),
  }

  // The Desk is one: one conversation, one sandbox, recorded while it runs,
  // and that sandbox is no Work's.
  val deskIsOne = db.desk.size() <= 1 and host.desk.size() <= 1
  val deskIsRecorded = host.desk != Set() implies db.desk != Set()
  val deskSandboxIsItsOwn = host.desk.intersect(host.sandboxes.keys()) == Set()

  // A finished Work keeps its workspace only while a sandbox is open in it.
  val finishedIsReleased = active.forall(w => isFinished(db.works.get(w)) implies isHeld(host, w))

  // Every workspace is a worktree of a project workit has cloned.
  val activeHasProject = active.forall(w => db.projectOf.get(w) != NoProject and isKnown(db.projectOf.get(w)))
  val projectsAreKnown = db.works.keys().forall(w => isKnown(db.projectOf.get(w)))

  // Releasing never pulls a workspace from under an open sandbox.
  val sandboxInsideWorkspace = host.sandboxes.keys().forall(x => host.sandboxes.get(x).in(active))

  action init = all {
    db' = { projects: Set(), works: Map(), projectOf: Map(), sessions: Map(), desk: Set() },
    host' = { workspaces: Set(), sandboxes: Map(), running: Map(), desk: Set() },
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
    become({ ...db, works: db.works.put(w, Backlog), projectOf: db.projectOf.put(w, p) }, host),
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

  // An agent frees a Work's disk before it is finished; whoever asks commits first.
  def canRelease(w: Id): bool = w.in(active) and not(isHeld(host, w))

  action release(w: Id): bool = all {
    canRelease(w),
    become(db, { ...host, workspaces: host.workspaces.exclude(Set(w)) }),
  }

  action releaseRefused(w: Id): bool = all {
    w.in(db.works.keys()),
    not(canRelease(w)),
    become(db, host),
  }

  // ---- Sandbox ----

  // A shell for a person. Like launching, it makes the workspace if the Work has none.
  def isFree(x: SandboxId): bool = not(x.in(host.sandboxes.keys())) and not(x.in(host.desk))

  def canOpen(w: Id, x: SandboxId): bool = and {
    w.in(active) or canCreateWorkspace(w),
    isFree(x),
  }

  action openSandbox(x: SandboxId, w: Id): bool = all {
    canOpen(w, x),
    become(db, { ...host, workspaces: host.workspaces.union(Set(w)), sandboxes: host.sandboxes.put(x, w) }),
  }

  action openSandboxRefused(x: SandboxId, w: Id): bool = all {
    w.in(db.works.keys()),
    not(canOpen(w, x)),
    become(db, host),
  }

  action closeSandbox(x: SandboxId): bool = all {
    x.in(host.sandboxes.keys()),
    become(db, settled(db, closing(host, Set(x)), host.sandboxes.get(x))),
  }

  // ---- Agent ----

  // The agent exits or a person stops it, and its sandbox closes with it.
  action stop(w: Id): bool = all {
    w.in(host.running.keys()),
    become(db, settled(db, closing(host, Set(host.running.get(w))), w)),
  }

  // Runs the Work's agent in sandbox x: it resumes the Work's conversation,
  // or starts one as s, a new session id, the first time.
  def canLaunch(w: Id, x: SandboxId, s: SessionId): bool = and {
    w.in(active) or canCreateWorkspace(w),
    isIdle(host, w),
    isFree(x),
    w.in(db.sessions.keys()) or isUnused(s),
  }

  def isUnused(s: SessionId): bool = db.sessions.keys().forall(v => db.sessions.get(v) != s) and not(s.in(db.desk))

  action launch(w: Id, x: SandboxId, s: SessionId): bool = all {
    canLaunch(w, x, s),
    val sessions = if (w.in(db.sessions.keys())) db.sessions else db.sessions.put(w, s)
    become({ ...db, sessions: sessions }, { ...host,
      workspaces: host.workspaces.union(Set(w)),
      sandboxes: host.sandboxes.put(x, w),
      running: host.running.put(w, x),
    }),
  }

  action launchRefused(w: Id, x: SandboxId, s: SessionId): bool = all {
    w.in(db.works.keys()),
    not(canLaunch(w, x, s)),
    become(db, host),
  }

  // ---- Desk ----

  // Runs the Desk in sandbox x: it resumes its conversation, or starts one as
  // s the first time.
  def canLaunchDesk(x: SandboxId, s: SessionId): bool = and {
    host.desk == Set(),
    isFree(x),
    db.desk != Set() or isUnused(s),
  }

  action launchDesk(x: SandboxId, s: SessionId): bool = all {
    canLaunchDesk(x, s),
    become({ ...db, desk: if (db.desk == Set()) Set(s) else db.desk }, { ...host, desk: Set(x) }),
  }

  action launchDeskRefused(x: SandboxId, s: SessionId): bool = all {
    not(canLaunchDesk(x, s)),
    become(db, host),
  }

  // The Desk exits or a person stops it.
  action stopDesk: bool = all {
    host.desk != Set(),
    become(db, { ...host, desk: Set() }),
  }

  // ---- what happens around the server ----

  // The host dies and the server comes back: every agent that was running,
  // the Desk included, runs again, resuming its session, and every shell is gone. The spec keeps
  // each agent's sandbox id; the server may give it a new one.
  action restart =
    val agents = host.running.keys().map(w => host.running.get(w))
    val h = closing(host, host.sandboxes.keys().exclude(agents))
    become(db, db.works.keys().fold(h, (acc, w) => settled(db, acc, w)))

  // ---- steps ----

  action step = {
    nondet w = IDS.oneOf()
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
      openSandbox(x, w), openSandboxRefused(x, w), closeSandbox(x),
      stop(w),
      launch(w, x, s), launchRefused(w, x, s),
      launchDesk(x, s), launchDeskRefused(x, s), stopDesk,
      restart,
    }
  }

  // ---- scenarios ----

  run launchResumesTheWorksConversationTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch("a", "x1", "s1"))
      .expect(active == Set("a") and host.running.get("a") == "x1" and db.sessions.get("a") == "s1")
      .then(stop("a"))
      .expect(host.sandboxes == Map())
      .then(launch("a", "x2", "s2"))
      .expect(host.running.get("a") == "x2" and db.sessions.get("a") == "s1")

  run runningSessionLocksTheTicketTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch("a", "x1", "s1"))
      .then(openSandbox("x2", "a"))
      .expect(not(canApply(Outside, "a")) and canApply(Inside("x1"), "a") and canApply(Inside("x2"), "a"))
      .then(stop("a"))
      .expect(canApply(Outside, "a"))

  run doneByTheAgentReleasesWhenItExitsTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch("a", "x1", "s1"))
      .then(apply(Inside("x1"), "a", Done))
      .expect(active == Set("a"))
      .then(stop("a"))
      .expect(host.sandboxes == Map() and active == Set() and db.sessions.get("a") == "s1")

  run releasedWorkResumesAfterReopenTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch("a", "x1", "s1"))
      .then(apply(Inside("x1"), "a", Done)).then(stop("a"))
      .then(apply(Outside, "a", InProgress))
      .then(launch("a", "x2", "s9"))
      .expect(active == Set("a") and host.running.get("a") == "x2")

  run personInASandboxHoldsTheReleaseTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(openSandbox("x1", "a"))
      .then(apply(Outside, "a", Done))
      .expect(active == Set("a") and host.sandboxes.keys() == Set("x1"))
      .then(closeSandbox("x1"))
      .expect(active == Set())

  run rebootResumesWhatWasRunningTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(createWork("b", In("p")))
      .then(launch("a", "x1", "s1")).then(launch("b", "x2", "s2"))
      .then(stop("b")).then(openSandbox("x3", "b")).then(restart)
      .expect(host.running.keys() == Set("a") and host.sandboxes.keys() == Set("x1"))

  run rebootKeepsAFinishedWorkForItsSessionTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch("a", "x1", "s1"))
      .then(apply(Inside("x1"), "a", Done)).then(restart)
      .expect(active == Set("a") and host.running.get("a") == "x1")
      .then(stop("a"))
      .expect(active == Set())

  run workspaceNeedsAProjectTest =
    init.then(addProject("p")).then(createWork("a", NoProject))
      .expect(not(canCreateWorkspace("a")))
      .then(moveTo(Outside, "a", In("p"))).then(openSandbox("x1", "a"))
      .expect(not(canMove(Outside, "a", NoProject)) and not(canMove(Outside, "a", In("q"))))

  run releasedUnfinishedWorkResumesTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launch("a", "x1", "s1"))
      .expect(not(canRelease("a")))
      .then(stop("a")).then(release("a"))
      .expect(active == Set() and db.works.get("a") == Backlog)
      .then(launch("a", "x2", "s9"))
      .expect(active == Set("a"))

  run finishedWorkGetsNoWorkspaceUntilReopenedTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(apply(Outside, "a", Done))
      .expect(not(canCreateWorkspace("a")))
      .then(apply(Outside, "a", ToDo)).then(openSandbox("x1", "a"))
      .expect(active == Set("a"))

  run deskResumesItsConversationAndActsFromOutsideTest =
    init.then(addProject("p")).then(createWork("a", In("p"))).then(launchDesk("x1", "s1"))
      .expect(not(canLaunch("a", "x1", "s2")) and not(canLaunch("a", "x2", "s1")))
      .then(launch("a", "x2", "s2"))
      .expect(not(canApply(Inside("x1"), "a")))
      .then(stopDesk).then(launchDesk("x3", "s3"))
      .expect(db.desk == Set("s1") and host.desk == Set("x3"))
      .then(restart)
      .expect(host.desk == Set("x3") and host.running.keys() == Set("a"))
}
