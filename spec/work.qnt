// A Work is the unit workit manages: a ticket, a workspace on disk,
// sandboxes opened in that workspace, and the agent sessions that run in
// them. One server owns all of it and handles one request at a time.
//
//   Work       createWork, apply: the server's database holds the ticket;
//              people and agents change it only through `apply`, and a
//              sandbox sees it as a read-only file. Open statuses move
//              freely; Done or Closed finish a Work; reopening is the only
//              way back
//   Workspace  create, delete: worktree, scratch and cache in one folder at
//              a path fixed for the Work; while it exists the Work is Active.
//              Only what is committed survives it: deleting the folder keeps
//              the branch and drops everything else. Deleting marks the
//              folder first, so a server that dies halfway finishes the job
//              when it comes back
//   Sandbox    open, close: confinement that writes only to its Work's
//              workspace and runs one program, an agent session or a shell
//              for a person; it closes when that program ends. People attach
//              to a sandbox as to a herdr pane
//   Session    start, stop, resume: an agent in a sandbox of its own. One
//              runs in a workspace at a time; while it runs, only requests
//              from inside the Work's sandboxes may change the ticket.
//              Resuming needs the agent's transcript, which lives outside the
//              workspace and which the agent may delete
//
// What a person asks for connects them:
//
//   launch     creates the workspace if needed, opens a sandbox, then starts
//              or resumes a session in it, as the person chooses
//   release    a finished Work whose sandboxes are all closed loses its
//              workspace; reopening and launching brings it back and resumes
//              where it left off
//   restore    after a reboot, every session that was running resumes, or
//              starts afresh when its transcript is gone
//
// The server tells a request's sandbox by the socket it arrives on, so a
// request cannot claim to come from inside when it does not.
module work {
  type Id = str
  type SandboxId = str
  type SessionId = str
  type Status = Backlog | ToDo | InProgress | InReview | Done | Closed
  type Actor = Outside | Inside(SandboxId)
  type Launch = Start(SessionId) | Resume(SessionId)

  pure val IDS = Set("a", "b", "c")
  pure val SANDBOX_IDS = Set("x1", "x2", "x3")
  pure val SESSION_IDS = Set("s1", "s2", "s3")
  pure val STATUSES = Set(Backlog, ToDo, InProgress, InReview, Done, Closed)
  pure val LIMIT = 2

  pure def isFinished(s: Status): bool = s == Done or s == Closed
  pure def restrict(m: a -> b, ks: Set[a]): a -> b = ks.mapBy(k => m.get(k))

  // The server's database.
  type Db = {
    works: Id -> Status,
    sessions: SessionId -> Id,        // recorded sessions and the Work they belong to
    toRestore: Set[SessionId],        // sessions the host was running when it died
  }

  // What exists on disk and in the host.
  type Host = {
    workspaces: Set[Id],              // Active Works
    deleting: Set[Id],                // workspaces marked for deletion, not yet gone
    sandboxes: SandboxId -> Id,       // open sandboxes and the Work they belong to
    running: SessionId -> SandboxId,  // running sessions and the sandbox they run in
    transcripts: Set[SessionId],      // sessions whose agent still keeps a transcript
  }

  // What went wrong, recorded so the properties can name it.
  type Trail = {
    strayDisk: bool,                  // something written outside every workspace
    intruded: Set[Id],                // Works changed from outside while a session ran
    closedByRelease: Set[SandboxId],  // sandboxes a release closed under whoever worked in them
  }

  var db: Db
  var host: Host
  var trail: Trail

  // ---- reading the state ----

  pure def ownerOf(d: Db, s: SessionId): Id = d.sessions.get(s)
  pure def isIdle(d: Db, h: Host, w: Id): bool = h.running.keys().forall(s => ownerOf(d, s) != w)
  pure def sandboxesIn(h: Host, w: Id): Set[SandboxId] = h.sandboxes.keys().filter(x => h.sandboxes.get(x) == w)
  pure def isUsable(h: Host, w: Id): bool = w.in(h.workspaces) and not(w.in(h.deleting))
  pure def isInside(h: Host, actor: Actor, w: Id): bool = match actor {
    | Outside => false
    | Inside(x) => x.in(h.sandboxes.keys()) and h.sandboxes.get(x) == w
  }

  val active = host.workspaces

  // Only the Work's own sandboxes may change a ticket while a session runs.
  def canApply(actor: Actor, w: Id): bool = isIdle(db, host, w) or isInside(host, actor, w)

  def canCreateWorkspace(w: Id): bool = and {
    w.in(db.works.keys()),
    not(isFinished(db.works.get(w))),
    not(w.in(active)),
    active.size() < LIMIT,
  }

  // ---- changing the host ----

  // Closing sandboxes ends the sessions inside them.
  pure def closing(h: Host, xs: Set[SandboxId]): Host = { ...h,
    sandboxes: restrict(h.sandboxes, h.sandboxes.keys().exclude(xs)),
    running: restrict(h.running, h.running.keys().filter(s => not(h.running.get(s).in(xs)))),
  }

  pure def removing(h: Host, w: Id): Host = { ...h,
    workspaces: h.workspaces.exclude(Set(w)),
    deleting: h.deleting.exclude(Set(w)),
  }

  // Closes the Work's sandboxes, then marks the folder for deletion.
  pure def deleting(h: Host, w: Id): Host =
    val closed = closing(h, sandboxesIn(h, w))
    { ...closed, deleting: closed.deleting.union(Set(w)) }

  // A finished Work with no sandbox open and no session waiting to be
  // restored is released at once.
  pure def settled(d: Db, h: Host, w: Id): Host =
    if (and {
      isUsable(h, w),
      isFinished(d.works.get(w)),
      sandboxesIn(h, w) == Set(),
      d.toRestore.forall(s => ownerOf(d, s) != w),
    })
      deleting(h, w)
    else h

  action become(d: Db, h: Host): bool = all {
    db' = d,
    host' = h,
    trail' = trail,
  }

  // Settles Work w after h, recording any sandbox the release closed.
  action becomeSettled(d: Db, h: Host, w: Id): bool =
    val r = settled(d, h, w)
    all {
      db' = d,
      host' = r,
      trail' = { ...trail, closedByRelease: trail.closedByRelease.union(h.sandboxes.keys().exclude(r.sandboxes.keys())) },
    }

  // ---- properties ----

  // Every running session can be resumed later.
  val runningIsRecorded = host.running.keys().subseteq(db.sessions.keys())
  val runningHasTranscript = host.running.keys().subseteq(host.transcripts)

  // A session runs in an open sandbox of its own Work.
  val sessionInsideSandbox = host.running.keys().forall(s =>
    host.running.get(s).in(host.sandboxes.keys()) and host.sandboxes.get(host.running.get(s)) == ownerOf(db, s))

  // Agents never edit the same worktree at once.
  val oneSessionPerWorkspace = host.running.keys().forall(s1 => host.running.keys().forall(s2 =>
    ownerOf(db, s1) == ownerOf(db, s2) implies s1 == s2))

  // A session waiting to be restored is not running, so it resumes once.
  val restoreIsPending = db.toRestore.forall(s => not(s.in(host.running.keys())))

  // A finished Work keeps its workspace only for unfinished business: a
  // sandbox open, a session waiting to be restored, or a deletion under way.
  val finishedIsReleased = active.forall(w => isFinished(db.works.get(w)) implies or {
    sandboxesIn(host, w) != Set(),
    db.toRestore.exists(s => ownerOf(db, s) == w),
    w.in(host.deleting),
  })

  // Releasing never closes a sandbox; only whoever works in it does.
  val releaseWaitsForPeople = trail.closedByRelease == Set()

  // The rest hold as long as only workit and sandboxed agents act.
  val withinLimit = active.size() <= LIMIT
  val sandboxInsideWorkspace = host.sandboxes.keys().forall(x => isUsable(host, host.sandboxes.get(x)))
  val lockHolds = trail.intruded == Set()
  val allDiskOwned = not(trail.strayDisk)

  action init = all {
    db' = { works: Map(), sessions: Map(), toRestore: Set() },
    host' = { workspaces: Set(), deleting: Set(), sandboxes: Map(), running: Map(), transcripts: Set() },
    trail' = { strayDisk: false, intruded: Set(), closedByRelease: Set() },
  }

  // ---- Work ----

  action createWork(w: Id): bool = all {
    not(w.in(db.works.keys())),
    become({ ...db, works: db.works.put(w, Backlog) }, host),
  }

  // Open statuses move freely and may finish; a finished Work only reopens.
  def accepts(actor: Actor, w: Id, s: Status): bool = and {
    not(isFinished(db.works.get(w))) or not(isFinished(s)),
    canApply(actor, w),
  }

  // The server checks the sandbox a request `claims` to come from; under
  // workit's socket per sandbox, that is always the `actual` one.
  action apply(actual: Actor, claimed: Actor, w: Id, s: Status): bool = all {
    w.in(db.works.keys()),
    accepts(claimed, w, s),
    val d = { ...db, works: db.works.set(w, s) }
    val r = settled(d, host, w)
    val intruder = not(isIdle(db, host, w)) and not(isInside(host, actual, w))
    all {
      db' = d,
      host' = r,
      trail' = { ...trail,
        closedByRelease: trail.closedByRelease.union(host.sandboxes.keys().exclude(r.sandboxes.keys())),
        intruded: if (intruder) trail.intruded.union(Set(w)) else trail.intruded,
      },
    },
  }

  action applyRefused(actor: Actor, w: Id, s: Status): bool = all {
    w.in(db.works.keys()),
    not(accepts(actor, w, s)),
    become(db, host),
  }

  // ---- Workspace ----

  action createWorkspace(w: Id): bool = all {
    canCreateWorkspace(w),
    become(db, { ...host, workspaces: host.workspaces.union(Set(w)) }),
  }

  action createWorkspaceRefused(w: Id): bool = all {
    w.in(db.works.keys()),
    not(canCreateWorkspace(w)),
    become(db, host),
  }

  action deleteWorkspace(w: Id): bool = all {
    isUsable(host, w),
    become(db, deleting(host, w)),
  }

  // Removes a folder marked for deletion; a restarted server does the same
  // for one it marked before it died.
  action finishDeleting(w: Id): bool = all {
    w.in(host.deleting),
    become(db, removing(host, w)),
  }

  // ---- Sandbox ----

  // A shell for a person.
  action openSandbox(x: SandboxId, w: Id): bool = all {
    not(x.in(host.sandboxes.keys())),
    isUsable(host, w),
    become(db, { ...host, sandboxes: host.sandboxes.put(x, w) }),
  }

  action closeSandbox(x: SandboxId): bool = all {
    x.in(host.sandboxes.keys()),
    becomeSettled(db, closing(host, Set(x)), host.sandboxes.get(x)),
  }

  // ---- Session ----

  // The agent exits or a person stops it, and its sandbox closes with it.
  action stop(s: SessionId): bool = all {
    s.in(host.running.keys()),
    becomeSettled(db, closing(host, Set(host.running.get(s))), ownerOf(db, s)),
  }

  // ---- what a person asks for ----

  // What the server checks; whether a resumed session's transcript still
  // exists is for the caller to check.
  def canLaunch(w: Id, x: SandboxId, choice: Launch): bool = and {
    isUsable(host, w) or canCreateWorkspace(w),
    isIdle(db, host, w),
    not(x.in(host.sandboxes.keys())),
    match choice {
      | Start(s) => not(s.in(db.sessions.keys()))
      | Resume(s) => s.in(db.sessions.keys()) and ownerOf(db, s) == w
    },
  }

  action launch(w: Id, x: SandboxId, choice: Launch): bool = all {
    canLaunch(w, x, choice),
    val opened = { ...host,
      workspaces: host.workspaces.union(Set(w)),
      sandboxes: host.sandboxes.put(x, w),
    }
    match choice {
      | Start(s) => all {
          become(
            { ...db, sessions: db.sessions.put(s, w) },
            { ...opened, running: host.running.put(s, x), transcripts: host.transcripts.union(Set(s)) },
          ),
        }
      | Resume(s) => all {
          s.in(host.transcripts),
          become({ ...db, toRestore: db.toRestore.exclude(Set(s)) }, { ...opened, running: host.running.put(s, x) }),
        }
    },
  }

  action launchRefused(w: Id, x: SandboxId, choice: Launch): bool = all {
    not(canLaunch(w, x, choice)),
    become(db, host),
  }

  // After a reboot, each session that was running resumes in a new sandbox,
  // or a `fresh` session starts in its place when the transcript is gone.
  // One whose workspace is gone, or busy with a session a person resumed
  // meanwhile, stays recorded for a person to deal with.
  action restore(s: SessionId, x: SandboxId, fresh: SessionId): bool = all {
    s.in(db.toRestore),
    not(x.in(host.sandboxes.keys())),
    val w = ownerOf(db, s)
    val d = { ...db, toRestore: db.toRestore.exclude(Set(s)) }
    val opened = { ...host, sandboxes: host.sandboxes.put(x, w) }
    if (isUsable(host, w) and isIdle(db, host, w))
      if (s.in(host.transcripts))
        become(d, { ...opened, running: host.running.put(s, x) })
      else all {
        not(fresh.in(db.sessions.keys())),
        become(
          { ...d, sessions: d.sessions.put(fresh, w) },
          { ...opened, running: host.running.put(fresh, x), transcripts: host.transcripts.union(Set(fresh)) },
        ),
      }
    else
      becomeSettled(d, host, w),
  }

  // ---- what happens around the server ----

  // The host dies and comes back: every sandbox has closed, folders and
  // marks stay, and the server releases what it now can.
  action hostDies =
    val d = { ...db, toRestore: db.toRestore.union(host.running.keys()) }
    val h = { ...host, sandboxes: Map(), running: Map() }
    become(d, d.works.keys().fold(h, (acc, w) => settled(d, acc, w)))

  // The agent deletes an old transcript, as Claude Code does after
  // cleanupPeriodDays.
  action transcriptExpires(s: SessionId): bool = all {
    s.in(host.transcripts),
    not(s.in(host.running.keys())),
    become(db, { ...host, transcripts: host.transcripts.exclude(Set(s)) }),
  }

  // ---- bypass paths ----

  // A person deletes a folder by hand; the sandboxes in it stay open.
  action removeByHand(w: Id): bool = all {
    w.in(active),
    become(db, removing(host, w)),
  }

  // An agent hands work to a daemon outside its sandbox, as Codex does
  // unless started with --no-daemon.
  action writeThroughDaemon(s: SessionId): bool = all {
    s.in(host.running.keys()),
    db' = db,
    host' = host,
    trail' = { ...trail, strayDisk: true },
  }

  // A request from outside claims a sandbox it does not come from.
  action forgeInside(w: Id, x: SandboxId, s: Status): bool = apply(Outside, Inside(x), w, s)

  // ---- steps ----

  action workitStep = {
    nondet w = IDS.oneOf()
    nondet x = SANDBOX_IDS.oneOf()
    nondet s = SESSION_IDS.oneOf()
    nondet fresh = SESSION_IDS.oneOf()
    nondet status = STATUSES.oneOf()
    nondet actor = Set(Outside, Inside(x)).oneOf()
    nondet choice = Set(Start(s), Resume(s)).oneOf()
    any {
      createWork(w), apply(actor, actor, w, status), applyRefused(actor, w, status),
      createWorkspace(w), createWorkspaceRefused(w), deleteWorkspace(w), finishDeleting(w),
      openSandbox(x, w), closeSandbox(x),
      stop(s),
      launch(w, x, choice), launchRefused(w, x, choice), restore(s, x, fresh),
      hostDies, transcriptExpires(s),
    }
  }

  action bypassStep = {
    nondet w = IDS.oneOf()
    nondet x = SANDBOX_IDS.oneOf()
    nondet s = SESSION_IDS.oneOf()
    nondet status = STATUSES.oneOf()
    any { removeByHand(w), writeThroughDaemon(s), forgeInside(w, x, status) }
  }

  action step = any { workitStep, bypassStep }

  // ---- scenarios ----

  run launchLetsThePersonChooseTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .expect(active == Set("a") and host.running.get("s1") == "x1")
      .then(stop("s1"))
      .expect(host.sandboxes == Map())
      .then(launch("a", "x2", Resume("s1")))
      .expect(host.running.get("s1") == "x2" and db.sessions.keys() == Set("s1"))

  run runningSessionLocksTheTicketTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .then(openSandbox("x2", "a"))
      .expect(not(canApply(Outside, "a")) and canApply(Inside("x1"), "a") and canApply(Inside("x2"), "a"))
      .then(stop("s1"))
      .expect(canApply(Outside, "a"))

  run doneByTheAgentReleasesWhenItExitsTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .then(apply(Inside("x1"), Inside("x1"), "a", Done))
      .expect(active == Set("a") and host.deleting == Set())
      .then(stop("s1"))
      .expect(host.sandboxes == Map() and host.deleting == Set("a"))
      .then(finishDeleting("a"))
      .expect(active == Set() and db.sessions.keys() == Set("s1"))

  run releasedWorkResumesAfterReopenTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .then(apply(Inside("x1"), Inside("x1"), "a", Done)).then(stop("s1")).then(finishDeleting("a"))
      .then(apply(Outside, Outside, "a", InProgress))
      .then(launch("a", "x2", Resume("s1")))
      .expect(active == Set("a") and host.running.get("s1") == "x2")

  run personInASandboxHoldsTheReleaseTest =
    init.then(createWork("a")).then(createWorkspace("a")).then(openSandbox("x1", "a"))
      .then(apply(Outside, Outside, "a", Done))
      .expect(active == Set("a") and host.deleting == Set() and host.sandboxes.keys() == Set("x1"))
      .then(closeSandbox("x1"))
      .expect(host.deleting == Set("a"))

  run deletionFinishesAfterTheServerDiesTest =
    init.then(createWork("a")).then(createWorkspace("a")).then(deleteWorkspace("a"))
      .then(hostDies)
      .expect(host.deleting == Set("a") and active == Set("a"))
      .then(finishDeleting("a"))
      .expect(active == Set())

  run rebootResumesWhatWasRunningTest =
    init.then(createWork("a")).then(createWork("b"))
      .then(launch("a", "x1", Start("s1"))).then(launch("b", "x2", Start("s2")))
      .then(stop("s2")).then(hostDies)
      .expect(db.toRestore == Set("s1") and host.running == Map())
      .then(restore("s1", "x3", "s3"))
      .expect(host.running.keys() == Set("s1") and db.toRestore == Set())

  run rebootKeepsAFinishedWorkForItsSessionTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .then(apply(Inside("x1"), Inside("x1"), "a", Done)).then(hostDies)
      .expect(active == Set("a") and host.deleting == Set())
      .then(restore("s1", "x2", "s2"))
      .expect(host.running.get("s1") == "x2")

  run rebootStartsAfreshWithoutTranscriptTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .then(hostDies).then(transcriptExpires("s1"))
      .then(restore("s1", "x2", "s2"))
      .expect(host.running.keys() == Set("s2") and db.sessions.get("s2") == "a" and db.toRestore == Set())

  run forgedInsideBreaksTheLockTest =
    init.then(createWork("a")).then(launch("a", "x1", Start("s1")))
      .then(forgeInside("a", "x1", Closed))
      .expect(trail.intruded == Set("a"))

  run finishedWorkTakesNoSlotTest =
    init.then(createWork("a")).then(apply(Outside, Outside, "a", Done))
      .expect(not(canCreateWorkspace("a")))
      .then(apply(Outside, Outside, "a", ToDo)).then(createWorkspace("a"))
      .expect(active == Set("a"))
}
