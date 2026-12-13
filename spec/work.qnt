// A Work is the unit workit manages: a ticket in git, a workspace on disk,
// sandboxes opened in that workspace, and the agent sessions that run in
// them. Each part has its own lifecycle; the connections below are the only
// rules that tie them.
//
//   Work       createWork, setStatus: open statuses move freely; Done or
//              Closed finish it; reopening is the only way back
//   Workspace  create, delete: worktree, scratch and cache in one folder;
//              while it exists the Work is Active
//   Sandbox    open, close: a confined shell that can write only to its
//              Work's workspace
//   Session    start, stop, resume: an agent inside a sandbox; its id is
//              recorded in git, so it can resume in a later sandbox. One
//              session runs in a workspace at a time; parallel work is
//              split into separate Works
//
// What a person asks workit for connects them:
//
//   launch     a session for a Work: creates the workspace if needed, opens
//              a sandbox, then starts or resumes, as the person chooses
//   release    a finished Work: closes its sandboxes and deletes the workspace
//   restore    after a reboot: resumes every session that was running
//
// Nothing here is stored as a status: Active means the folder exists, Open
// and Running mean the host holds the process.
module work {
  type Id = str
  type SandboxId = str
  type SessionId = str
  type Status = Backlog | ToDo | InProgress | InReview | Done | Closed
  type Launch = Start(SessionId) | Resume(SessionId)

  pure val IDS = Set("a", "b", "c")
  pure val SANDBOX_IDS = Set("x1", "x2", "x3")
  pure val SESSION_IDS = Set("s1", "s2", "s3")
  pure val STATUSES = Set(Backlog, ToDo, InProgress, InReview, Done, Closed)
  pure val LIMIT = 2

  pure def isFinished(s: Status): bool = s == Done or s == Closed
  pure def restrict(m: a -> b, ks: Set[a]): a -> b = ks.mapBy(k => m.get(k))

  // ---- git ----
  var works: Id -> Status
  var sessions: SessionId -> Id         // recorded sessions and the Work they belong to

  // ---- disk ----
  var workspaces: Id -> bool            // Active Works; true when the worktree has uncommitted work

  // ---- host ----
  var sandboxes: SandboxId -> Id        // open sandboxes and the Work whose workspace they write to
  var running: SessionId -> SandboxId   // running sessions and the sandbox they run in
  var toRestore: Set[SessionId]         // sessions the host was running when it died

  // ---- what bypass paths leave behind ----
  var lost: Set[Id]                     // uncommitted work deleted with its folder
  var strayDisk: bool                   // something written outside every workspace

  val active = workspaces.keys()
  def ownerOf(s: SessionId): Id = sessions.get(s)
  def sandboxesIn(w: Id): Set[SandboxId] = sandboxes.keys().filter(x => sandboxes.get(x) == w)
  def isIdle(w: Id): bool = running.keys().forall(s => ownerOf(s) != w)

  // Closing sandboxes ends the sessions inside them.
  def sandboxesAfterClosing(xs: Set[SandboxId]): SandboxId -> Id =
    restrict(sandboxes, sandboxes.keys().exclude(xs))
  def runningAfterClosing(xs: Set[SandboxId]): SessionId -> SandboxId =
    restrict(running, running.keys().filter(s => not(running.get(s).in(xs))))

  // Deleting a folder deletes its uncommitted work with it.
  def workspacesAfterDeleting(w: Id): Id -> bool = restrict(workspaces, active.exclude(Set(w)))
  def lostAfterDeleting(w: Id): Set[Id] = if (workspaces.get(w)) lost.union(Set(w)) else lost

  // ---- properties ----

  // Every running session can be resumed later.
  val runningIsRecorded = running.keys().subseteq(sessions.keys())

  // A session runs in an open sandbox of its own Work.
  val sessionInsideSandbox = running.keys().forall(s =>
    running.get(s).in(sandboxes.keys()) and sandboxes.get(running.get(s)) == ownerOf(s))

  // Agents never edit the same worktree at once.
  val oneSessionPerWorkspace = running.keys().forall(s1 => running.keys().forall(s2 =>
    ownerOf(s1) == ownerOf(s2) implies s1 == s2))

  // A session waiting to be restored is not running, so it resumes once.
  val restoreIsPending = toRestore.forall(s => not(s.in(running.keys())))

  // The rest hold as long as only workit and sandboxed agents act.
  val withinLimit = active.size() <= LIMIT
  val sandboxInsideWorkspace = sandboxes.keys().forall(x => sandboxes.get(x).in(active))
  val noLoss = lost == Set()
  val allDiskOwned = not(strayDisk)

  action init = all {
    works' = Map(),
    sessions' = Map(),
    workspaces' = Map(),
    sandboxes' = Map(),
    running' = Map(),
    toRestore' = Set(),
    lost' = Set(),
    strayDisk' = false,
  }

  // ---- Work ----

  action createWork(w: Id): bool = all {
    not(w.in(works.keys())),
    works' = works.put(w, Backlog),
    sessions' = sessions, workspaces' = workspaces, sandboxes' = sandboxes, running' = running,
    lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  // Open statuses move freely and may finish; a finished Work only reopens.
  action setStatus(w: Id, s: Status): bool = all {
    w.in(works.keys()),
    not(isFinished(works.get(w))) or not(isFinished(s)),
    works' = works.set(w, s),
    sessions' = sessions, workspaces' = workspaces, sandboxes' = sandboxes, running' = running,
    lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  // ---- Workspace ----

  // Creates the folder from the Work's branch. Only open Works take a slot.
  def canCreateWorkspace(w: Id): bool = and {
    w.in(works.keys()),
    not(isFinished(works.get(w))),
    not(w.in(active)),
    active.size() < LIMIT,
  }

  action createWorkspace(w: Id): bool = all {
    canCreateWorkspace(w),
    workspaces' = workspaces.put(w, false),
    works' = works, sessions' = sessions, sandboxes' = sandboxes, running' = running,
    lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  // Closes the Work's sandboxes first, so nothing writes after the check;
  // deletes the folder only when all work is in git. Releasing a finished
  // Work is the same step.
  action deleteWorkspace(w: Id): bool = all {
    w.in(active),
    val clean = not(workspaces.get(w))
    all {
      sandboxes' = sandboxesAfterClosing(sandboxesIn(w)),
      running' = runningAfterClosing(sandboxesIn(w)),
      workspaces' = if (clean) workspacesAfterDeleting(w) else workspaces,
      lost' = if (clean) lostAfterDeleting(w) else lost,
      works' = works, sessions' = sessions, strayDisk' = strayDisk,
      toRestore' = toRestore,
    },
  }

  // ---- Sandbox ----

  action openSandbox(x: SandboxId, w: Id): bool = all {
    not(x.in(sandboxes.keys())),
    w.in(active),
    sandboxes' = sandboxes.put(x, w),
    works' = works, sessions' = sessions, workspaces' = workspaces, running' = running,
    lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  action closeSandbox(x: SandboxId): bool = all {
    x.in(sandboxes.keys()),
    sandboxes' = sandboxesAfterClosing(Set(x)),
    running' = runningAfterClosing(Set(x)),
    works' = works, sessions' = sessions, workspaces' = workspaces, lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  // ---- Session ----

  action start(s: SessionId, x: SandboxId): bool = all {
    not(s.in(sessions.keys())),
    x.in(sandboxes.keys()),
    isIdle(sandboxes.get(x)),
    sessions' = sessions.put(s, sandboxes.get(x)),
    running' = running.put(s, x),
    works' = works, workspaces' = workspaces, sandboxes' = sandboxes, lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  action resume(s: SessionId, x: SandboxId): bool = all {
    s.in(sessions.keys()),
    not(s.in(running.keys())),
    x.in(sandboxes.keys()),
    sandboxes.get(x) == ownerOf(s),
    isIdle(ownerOf(s)),
    running' = running.put(s, x),
    works' = works, sessions' = sessions, workspaces' = workspaces, sandboxes' = sandboxes,
    lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore.exclude(Set(s)),
  }

  action stop(s: SessionId): bool = all {
    s.in(running.keys()),
    running' = restrict(running, running.keys().exclude(Set(s))),
    works' = works, sessions' = sessions, workspaces' = workspaces, sandboxes' = sandboxes,
    lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  // A running agent changes its Work's worktree, or commits the changes.
  action edit(s: SessionId): bool = all {
    s.in(running.keys()),
    ownerOf(s).in(active),
    workspaces' = workspaces.set(ownerOf(s), true),
    works' = works, sessions' = sessions, sandboxes' = sandboxes, running' = running,
    lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  action commit(s: SessionId): bool = all {
    s.in(running.keys()),
    ownerOf(s).in(active),
    workspaces' = workspaces.set(ownerOf(s), false),
    works' = works, sessions' = sessions, sandboxes' = sandboxes, running' = running,
    lost' = lost, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  // ---- what a person asks for ----

  // Creates the workspace if needed, opens a sandbox in it, then starts a new
  // session or resumes a recorded one, as the person chooses.
  action launch(w: Id, x: SandboxId, choice: Launch): bool = all {
    w.in(active) or canCreateWorkspace(w),
    isIdle(w),
    not(x.in(sandboxes.keys())),
    workspaces' = if (w.in(active)) workspaces else workspaces.put(w, false),
    sandboxes' = sandboxes.put(x, w),
    match choice {
      | Start(s) => all {
          not(s.in(sessions.keys())),
          sessions' = sessions.put(s, w),
          running' = running.put(s, x),
          toRestore' = toRestore,
        }
      | Resume(s) => all {
          s.in(sessions.keys()),
          ownerOf(s) == w,
          not(s.in(running.keys())),
          sessions' = sessions,
          running' = running.put(s, x),
          toRestore' = toRestore.exclude(Set(s)),
        }
    },
    works' = works, lost' = lost, strayDisk' = strayDisk,
  }

  // workit releases every finished Work it finds; a status changes when an
  // agent edits the ticket, so release cannot happen at that moment.
  action release(w: Id): bool = all {
    w.in(works.keys()),
    isFinished(works.get(w)),
    deleteWorkspace(w),
  }

  // After a reboot, each session that was running resumes in a new sandbox.
  // One whose workspace is gone, or busy with a session a person resumed
  // meanwhile, stays recorded for a person to resume.
  action restore(s: SessionId, x: SandboxId): bool = all {
    s.in(toRestore),
    not(x.in(sandboxes.keys())),
    toRestore' = toRestore.exclude(Set(s)),
    any {
      all {
        ownerOf(s).in(active),
        isIdle(ownerOf(s)),
        sandboxes' = sandboxes.put(x, ownerOf(s)),
        running' = running.put(s, x),
      },
      all {
        not(ownerOf(s).in(active) and isIdle(ownerOf(s))),
        sandboxes' = sandboxes,
        running' = running,
      },
    },
    works' = works, sessions' = sessions, workspaces' = workspaces, lost' = lost, strayDisk' = strayDisk,
  }

  // ---- the host dies: every sandbox closes, the folders stay ----

  action hostDies = all {
    sandboxes' = Map(),
    running' = Map(),
    toRestore' = toRestore.union(running.keys()),
    works' = works, sessions' = sessions, workspaces' = workspaces, lost' = lost, strayDisk' = strayDisk,
  }

  // ---- bypass paths ----

  // A person deletes a folder by hand; the sandboxes in it stay open.
  action removeByHand(w: Id): bool = all {
    w.in(active),
    workspaces' = workspacesAfterDeleting(w),
    lost' = lostAfterDeleting(w),
    works' = works, sessions' = sessions, sandboxes' = sandboxes, running' = running, strayDisk' = strayDisk,
    toRestore' = toRestore,
  }

  // An agent hands work to a daemon outside its sandbox, as Codex does
  // unless started with --no-daemon.
  action writeThroughDaemon(s: SessionId): bool = all {
    s.in(running.keys()),
    strayDisk' = true,
    works' = works, sessions' = sessions, workspaces' = workspaces, sandboxes' = sandboxes,
    running' = running, lost' = lost,
    toRestore' = toRestore,
  }

  // ---- steps ----

  action workitStep = {
    nondet w = IDS.oneOf()
    nondet x = SANDBOX_IDS.oneOf()
    nondet s = SESSION_IDS.oneOf()
    nondet status = STATUSES.oneOf()
    nondet choice = Set(Start(s), Resume(s)).oneOf()
    any {
      createWork(w), setStatus(w, status),
      createWorkspace(w), deleteWorkspace(w),
      openSandbox(x, w), closeSandbox(x),
      start(s, x), stop(s), resume(s, x),
      edit(s), commit(s),
      launch(w, x, choice), release(w), restore(s, x),
      hostDies,
    }
  }

  action bypassStep = {
    nondet w = IDS.oneOf()
    nondet s = SESSION_IDS.oneOf()
    any { removeByHand(w), writeThroughDaemon(s) }
  }

  action step = any { workitStep, bypassStep }

  // ---- scenarios ----

  run recreatedWorkspaceResumesTest =
    init.then(createWork("a")).then(createWorkspace("a"))
      .then(openSandbox("x1", "a")).then(start("s1", "x1"))
      .then(edit("s1")).then(commit("s1")).then(deleteWorkspace("a"))
      .expect(active == Set() and sandboxes == Map() and running == Map())
      .then(createWorkspace("a")).then(openSandbox("x2", "a")).then(resume("s1", "x2"))
      .expect(running.get("s1") == "x2" and sessions.get("s1") == "a")

  run stopKeepsSandboxOpenTest =
    init.then(createWork("a")).then(createWorkspace("a"))
      .then(openSandbox("x1", "a")).then(start("s1", "x1")).then(stop("s1"))
      .expect(sandboxes.keys() == Set("x1") and running == Map())
      .then(resume("s1", "x1"))
      .expect(running.get("s1") == "x1")

  run dirtyFinishKeepsWorkspaceTest =
    init.then(createWork("a")).then(createWorkspace("a"))
      .then(openSandbox("x1", "a")).then(start("s1", "x1"))
      .then(edit("s1")).then(setStatus("a", Done)).then(deleteWorkspace("a"))
      .expect(active == Set("a") and sandboxes == Map() and running == Map() and lost == Set())

  run launchLetsThePersonChooseTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .expect(active == Set("a") and running.get("s1") == "x1")
      .then(stop("s1")).then(closeSandbox("x1"))
      .then(launch("a", "x2", Resume("s1")))
      .expect(running.get("s1") == "x2" and sessions.keys() == Set("s1"))

  run rebootResumesWhatWasRunningTest =
    init.then(createWork("a")).then(createWork("b"))
      .then(launch("a", "x1", Start("s1"))).then(launch("b", "x2", Start("s2")))
      .then(stop("s2")).then(hostDies)
      .expect(toRestore == Set("s1") and running == Map())
      .then(restore("s1", "x3"))
      .expect(running.keys() == Set("s1") and toRestore == Set())

  run releaseFreesFinishedWorkTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .then(edit("s1")).then(commit("s1")).then(setStatus("a", Done)).then(release("a"))
      .expect(active == Set() and sandboxes == Map() and sessions.keys() == Set("s1"))

  run finishedWorkTakesNoSlotTest =
    init.then(createWork("a")).then(setStatus("a", Done))
      .expect(not(canCreateWorkspace("a")))
      .then(setStatus("a", ToDo)).then(createWorkspace("a"))
      .expect(active == Set("a"))
}
