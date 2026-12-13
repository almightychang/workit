// The backlog is the set of task folders, .backlog/<id>/task.md. `workit`
// writes them through a narrow path; agents also edit them directly, in any
// way. The properties below say how `workit list` must answer whatever the
// files contain.
//
// The pure definitions mirror the Rust crates: `load` is Store::load,
// `violationsOf` and `canStart` are TaskGraph. `observed` records what list
// shows after every step, so crates/store/tests/spec.rs can replay traces
// against the real code and compare.
module backlog {
  type Id = str
  type Status = Backlog | ToDo | InProgress | InReview | Done | Closed
  type Task = { status: Status, blockedBy: Set[Id], derivedFrom: Set[Id] }
  type File = Readable(Task) | Unreadable

  pure val IDS = Set("a", "b", "c", "d")
  pure val STATUSES = Set(Backlog, ToDo, InProgress, InReview, Done, Closed)
  pure val NEW_TASK = { status: Backlog, blockedBy: Set(), derivedFrom: Set() }

  pure def isFinished(t: Task): bool = t.status == Done or t.status == Closed

  // ---- load: readable tasks and broken ones ----

  type Loaded = { tasks: Id -> Task, broken: Set[Id] }

  pure def load(files: Id -> File): Loaded =
    val broken = files.keys().filter(i => files.get(i) == Unreadable)
    {
      tasks: files.keys().exclude(broken).mapBy(i => match files.get(i) {
        | Readable(t) => t
        | Unreadable => NEW_TASK
      }),
      broken: broken,
    }

  // ---- relations: each kind is its own space of arrows ----

  type Kind = BlockedBy | DerivedFrom
  pure val KINDS = Set(BlockedBy, DerivedFrom)

  pure def targets(tasks: Id -> Task, k: Kind, i: Id): Set[Id] = match k {
    | BlockedBy => tasks.get(i).blockedBy
    | DerivedFrom => tasks.get(i).derivedFrom
  }

  pure def reach(edges: Id -> Set[Id], from: Set[Id]): Set[Id] =
    pure def successors(j) = if (j.in(edges.keys())) edges.get(j) else Set()
    IDS.fold(from.fold(Set(), (acc, j) => acc.union(successors(j))), (reached, _) =>
      reached.union(reached.fold(Set(), (acc, j) => acc.union(successors(j)))))

  pure def written(tasks: Id -> Task, k: Kind): Id -> Set[Id] =
    tasks.keys().mapBy(i => targets(tasks, k, i))

  pure def unresolved(tasks: Id -> Task, k: Kind, i: Id): Set[Id] =
    targets(tasks, k, i).exclude(tasks.keys())

  pure def inCycle(tasks: Id -> Task, k: Kind, i: Id): bool =
    i.in(reach(written(tasks, k), Set(i)))

  // ---- parse: the same construction for every kind ----

  type Node = Edges(Set[Id]) | Broken

  pure def isBroken(tasks: Id -> Task, k: Kind, i: Id): bool =
    unresolved(tasks, k, i) != Set() or inCycle(tasks, k, i)

  pure def dag(tasks: Id -> Task, k: Kind): Id -> Node =
    tasks.keys().mapBy(i => if (isBroken(tasks, k, i)) Broken else Edges(targets(tasks, k, i)))

  pure def kept(tasks: Id -> Task, k: Kind): Id -> Set[Id] =
    tasks.keys().filter(i => not(isBroken(tasks, k, i))).mapBy(i => targets(tasks, k, i))

  type Violation =
    | UnresolvedTarget({ kind: Kind, from: Id, target: Id })
    | Cycle({ kind: Kind, through: Id })

  pure def violationsOf(tasks: Id -> Task): Set[Violation] =
    KINDS.fold(Set(), (acc, k) => acc
      .union(tasks.keys().fold(Set(), (found, i) => found.union(
        unresolved(tasks, k, i).map(t => UnresolvedTarget({ kind: k, from: i, target: t })))))
      .union(tasks.keys().filter(i => inCycle(tasks, k, i)).map(i => Cycle({ kind: k, through: i }))))

  // ---- logic on the blocked-by space ----

  pure def canStart(tasks: Id -> Task, i: Id): bool = match dag(tasks, BlockedBy).get(i) {
    | Edges(blockers) => blockers.forall(b => isFinished(tasks.get(b)))
    | Broken => false
  }

  // ---- what `workit list` shows ----

  type Observation = { broken: Set[Id], violations: Set[Violation], startable: Set[Id] }

  pure def observe(files: Id -> File): Observation =
    val backlog = load(files)
    {
      broken: backlog.broken,
      violations: violationsOf(backlog.tasks),
      startable: backlog.tasks.keys().filter(i => canStart(backlog.tasks, i)),
    }

  // ---- state ----

  var files: Id -> File
  var observed: Observation

  val tasks = load(files).tasks
  val broken = load(files).broken
  val violations = violationsOf(tasks)
  val unfinished = tasks.keys().filter(i => not(isFinished(tasks.get(i))))

  // ---- properties: hold whatever the files contain ----

  // Every file is loaded as exactly what it says, or reported broken.
  val loadIsFaithful = files.keys().forall(i => match files.get(i) {
    | Readable(t) => i.in(tasks.keys()) and tasks.get(i) == t and not(i.in(broken))
    | Unreadable => i.in(broken) and not(i.in(tasks.keys()))
  })

  // Every kept arrow points at a node of the same space, broken or not.
  val dagClosed = KINDS.forall(k =>
    kept(tasks, k).keys().forall(i => kept(tasks, k).get(i).subseteq(dag(tasks, k).keys())))

  // No node of a space reaches itself through kept arrows.
  val dagAcyclic = KINDS.forall(k =>
    kept(tasks, k).keys().forall(i => not(i.in(reach(kept(tasks, k), Set(i))))))

  // A broken node is always named by a violation of its own kind.
  val brokenIsExplained = KINDS.forall(k => tasks.keys().forall(i => isBroken(tasks, k, i) implies
    violations.exists(v => match v {
      | UnresolvedTarget(u) => u.kind == k and u.from == i
      | Cycle(c) => c.kind == k and c.through == i
    })))

  // A task called startable has every written blocker readable and finished.
  val noFalseReady = tasks.keys().forall(i => canStart(tasks, i) implies
    tasks.get(i).blockedBy.forall(b => b.in(tasks.keys()) and isFinished(tasks.get(b))))

  // With nothing reported, every file is read, parsing drops no arrow,
  // and some unfinished task can start.
  val silenceMeansIntact = (broken == Set() and violations == Set()) implies and {
    tasks.keys() == files.keys(),
    KINDS.forall(k => tasks.keys().forall(i => dag(tasks, k).get(i) == Edges(targets(tasks, k, i)))),
    unfinished != Set() implies unfinished.exists(i => canStart(tasks, i)),
  }

  // Only workit writes: nothing is reported.
  val workitPreserves = broken == Set() and violations == Set()

  // ---- actions ----

  action init = all {
    files' = Map(),
    observed' = observe(Map()),
  }

  action workitNew(i: Id): bool = all {
    not(i.in(files.keys())),
    files' = files.put(i, Readable(NEW_TASK)),
    observed' = observe(files.put(i, Readable(NEW_TASK))),
  }

  action agentWrite(i: Id, content: File): bool = all {
    files' = files.put(i, content),
    observed' = observe(files.put(i, content)),
  }

  action agentDelete(i: Id): bool =
    val rest = files.keys().exclude(Set(i)).mapBy(j => files.get(j))
    all {
      i.in(files.keys()),
      files' = rest,
      observed' = observe(rest),
    }

  action workitStep = {
    nondet i = IDS.oneOf()
    workitNew(i)
  }

  action agentStep = {
    nondet i = IDS.oneOf()
    nondet status = STATUSES.oneOf()
    nondet blockers = IDS.powerset().oneOf()
    nondet origins = IDS.powerset().oneOf()
    nondet unreadable = Set(true, false).oneOf()
    val content = if (unreadable) Unreadable
      else Readable({ status: status, blockedBy: blockers, derivedFrom: origins })
    any {
      agentWrite(i, content),
      agentDelete(i),
    }
  }

  action step = any { workitStep, agentStep }
}
