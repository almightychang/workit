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

  // ---- what the files mean ----

  def resolves(i: Id): bool = i.in(readable)

  def waitsOn(i: Id): Set[Id] =
    def blockersOf(j) = if (resolves(j)) task(j).blockedBy else Set()
    IDS.fold(blockersOf(i), (reached, _) =>
      reached.union(reached.fold(Set(), (acc, j) => acc.union(blockersOf(j)))))

  def canStart(i: Id): bool =
    task(i).blockedBy.forall(b => resolves(b) and isFinished(task(b)))

  val unfinished = readable.filter(i => not(isFinished(task(i))))

  val nobodyWaitsForever = unfinished != Set() implies unfinished.exists(i => canStart(i))

  // ---- what `workit list` reports ----

  type Violation =
    | UnreadableFile(Id)
    | UnknownTarget({ from: Id, target: Id })
    | BlockingCycle(Id)

  val violations: Set[Violation] =
    ids.filter(i => not(isReadable(i))).map(i => UnreadableFile(i))
      .union(readable.fold(Set(), (acc, i) =>
        acc.union(task(i).blockedBy.union(task(i).derivedFrom)
          .filter(target => not(target.in(ids)))
          .map(target => UnknownTarget({ from: i, target: target })))))
      .union(ids.filter(i => i.in(waitsOn(i))).map(i => BlockingCycle(i)))

  def concerns(v: Violation, i: Id): bool = match v {
    | UnreadableFile(j) => j == i
    | UnknownTarget(u) => u.target == i
    | BlockingCycle(j) => j == i
  }

  val finishedIds = readable.filter(i => isFinished(task(i)))

  def reportedReady(i: Id): bool = task(i).blockedBy.subseteq(finishedIds)

  // ---- properties ----

  // When list reports nothing, every relation names a readable task and some
  // unfinished task can start.
  val silenceMeansSound = violations == Set() implies and {
    readable.forall(i => task(i).blockedBy.union(task(i).derivedFrom).forall(j => resolves(j))),
    nobodyWaitsForever,
  }

  // A task list calls ready can start, whatever the files contain.
  val noFalseReady = readable.forall(i => reportedReady(i) implies canStart(i))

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
