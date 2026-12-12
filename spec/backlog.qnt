// The backlog is the set of task folders, .backlog/<id>/task.md. `workit`
// writes them through a narrow path; agents also edit them directly, in any
// way. The properties below say how `workit list` must answer whatever the
// files contain.
module backlog {
  type Id = str
  type Status = Backlog | ToDo | InProgress | InReview | Done | Closed
  type Task = { status: Status, blockedBy: Set[Id], derivedFrom: Set[Id] }
  type File = Readable(Task) | Unreadable

  pure val IDS = Set("a", "b", "c", "d")
  pure val STATUSES = Set(Backlog, ToDo, InProgress, InReview, Done, Closed)

  var files: Id -> File

  // ---- reading the files ----

  def isReadable(i: Id): bool = match files.get(i) {
    | Readable(_) => true
    | Unreadable => false
  }

  def task(i: Id): Task = match files.get(i) {
    | Readable(t) => t
    | Unreadable => { status: Backlog, blockedBy: Set(), derivedFrom: Set() }
  }

  val ids = files.keys()
  val readable = ids.filter(i => isReadable(i))

  def isFinished(t: Task): bool = t.status == Done or t.status == Closed

  // ---- relations: each kind is its own space of arrows ----

  type Kind = BlockedBy | DerivedFrom
  pure val KINDS = Set(BlockedBy, DerivedFrom)

  def targets(k: Kind, i: Id): Set[Id] = match k {
    | BlockedBy => task(i).blockedBy
    | DerivedFrom => task(i).derivedFrom
  }

  pure def reach(edges: Id -> Set[Id], from: Set[Id]): Set[Id] =
    pure def successors(j) = if (j.in(edges.keys())) edges.get(j) else Set()
    IDS.fold(from.fold(Set(), (acc, j) => acc.union(successors(j))), (reached, _) =>
      reached.union(reached.fold(Set(), (acc, j) => acc.union(successors(j)))))

  def written(k: Kind): Id -> Set[Id] = readable.mapBy(i => targets(k, i))

  def unresolved(k: Kind, i: Id): Set[Id] = targets(k, i).exclude(readable)

  def inCycle(k: Kind, i: Id): bool = i.in(reach(written(k), Set(i)))

  // ---- parse: the same construction for every kind ----

  type Node = Edges(Set[Id]) | Broken

  def isBroken(k: Kind, i: Id): bool = unresolved(k, i) != Set() or inCycle(k, i)

  def dag(k: Kind): Id -> Node =
    readable.mapBy(i => if (isBroken(k, i)) Broken else Edges(targets(k, i)))

  def kept(k: Kind): Id -> Set[Id] =
    readable.filter(i => not(isBroken(k, i))).mapBy(i => targets(k, i))

  type Violation =
    | UnreadableFile(Id)
    | UnresolvedTarget({ kind: Kind, from: Id, target: Id })
    | Cycle({ kind: Kind, through: Id })

  val violations: Set[Violation] =
    ids.exclude(readable).map(i => UnreadableFile(i))
      .union(KINDS.fold(Set(), (acc, k) => acc
        .union(readable.fold(Set(), (found, i) => found.union(
          unresolved(k, i).map(t => UnresolvedTarget({ kind: k, from: i, target: t })))))
        .union(readable.filter(i => inCycle(k, i)).map(i => Cycle({ kind: k, through: i })))))

  // ---- logic on the blocked-by space ----

  def canStart(i: Id): bool = match dag(BlockedBy).get(i) {
    | Edges(blockers) => blockers.forall(b => isFinished(task(b)))
    | Broken => false
  }

  val unfinished = readable.filter(i => not(isFinished(task(i))))

  // ---- properties: hold whatever the files contain ----

  // Every kept arrow points at a node of the same space, broken or not.
  val dagClosed = KINDS.forall(k =>
    kept(k).keys().forall(i => kept(k).get(i).subseteq(dag(k).keys())))

  // No node of a space reaches itself through kept arrows.
  val dagAcyclic = KINDS.forall(k =>
    kept(k).keys().forall(i => not(i.in(reach(kept(k), Set(i))))))

  // A broken node is always named by a violation of its own kind.
  val brokenIsExplained = KINDS.forall(k => readable.forall(i => isBroken(k, i) implies
    violations.exists(v => match v {
      | UnreadableFile(_) => false
      | UnresolvedTarget(u) => u.kind == k and u.from == i
      | Cycle(c) => c.kind == k and c.through == i
    })))

  // A task called startable has every written blocker readable and finished.
  val noFalseReady = readable.forall(i => canStart(i) implies
    task(i).blockedBy.forall(b => b.in(readable) and isFinished(task(b))))

  // With nothing reported, every file is read, parsing drops no arrow,
  // and some unfinished task can start.
  val silenceMeansIntact = violations == Set() implies and {
    readable == ids,
    KINDS.forall(k => readable.forall(i => dag(k).get(i) == Edges(targets(k, i)))),
    unfinished != Set() implies unfinished.exists(i => canStart(i)),
  }

  // Only workit writes: the files stay free of violations.
  val workitPreserves = violations == Set()

  // ---- actions ----

  action init = files' = Map()

  action workitNew(i: Id): bool = all {
    not(i.in(ids)),
    files' = files.put(i, Readable({ status: Backlog, blockedBy: Set(), derivedFrom: Set() })),
  }

  action agentWrite(i: Id, content: File): bool = files' = files.put(i, content)

  action agentDelete(i: Id): bool = all {
    i.in(ids),
    files' = ids.exclude(Set(i)).mapBy(j => files.get(j)),
  }

  action workitStep = {
    nondet i = IDS.oneOf()
    workitNew(i)
  }

  action agentStep = {
    nondet i = IDS.oneOf()
    nondet status = STATUSES.oneOf()
    nondet blockedBy = IDS.powerset().oneOf()
    nondet derivedFrom = IDS.powerset().oneOf()
    nondet broken = Set(true, false).oneOf()
    val content = if (broken) Unreadable
      else Readable({ status: status, blockedBy: blockedBy, derivedFrom: derivedFrom })
    any {
      agentWrite(i, content),
      agentDelete(i),
    }
  }

  action step = any { workitStep, agentStep }
}
