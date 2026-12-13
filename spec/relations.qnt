// A ticket's status moves freely among open statuses and may finish; a
// finished ticket only reopens.
//
// Works relate to each other: one is blocked by another, or derived from
// another. Relations are information for people and agents; workit enforces
// nothing with them. `apply` only keeps their shape: every target exists and
// no kind of relation runs in a circle. A Work is shown blocked while any of
// its blockers is unfinished, whatever happens to that blocker.
//
// Works are never deleted, only Closed, so a target never disappears.
module relations {
  type Id = str
  type Status = Backlog | ToDo | InProgress | InReview | Done | Closed
  type Ticket = { status: Status, blockedBy: Set[Id], derivedFrom: Set[Id] }
  type Kind = BlockedBy | DerivedFrom

  pure val IDS = Set("a", "b", "c", "d")
  pure val STATUSES = Set(Backlog, ToDo, InProgress, InReview, Done, Closed)
  pure val KINDS = Set(BlockedBy, DerivedFrom)
  pure val NEW_TICKET = { status: Backlog, blockedBy: Set(), derivedFrom: Set() }

  pure def isFinished(s: Status): bool = s == Done or s == Closed

  pure def targets(t: Ticket, k: Kind): Set[Id] = match k {
    | BlockedBy => t.blockedBy
    | DerivedFrom => t.derivedFrom
  }

  pure def reach(works: Id -> Ticket, k: Kind, from: Set[Id]): Set[Id] =
    pure def successors(js: Set[Id]): Set[Id] =
      js.filter(j => j.in(works.keys())).fold(Set(), (acc, j) => acc.union(targets(works.get(j), k)))
    IDS.fold(successors(from), (reached, _) => reached.union(successors(reached)))

  pure def isWellFormed(works: Id -> Ticket): bool = works.keys().forall(i => KINDS.forall(k =>
    targets(works.get(i), k).subseteq(works.keys()) and not(i.in(reach(works, k, Set(i))))))

  pure def isBlocked(works: Id -> Ticket, i: Id): bool =
    works.get(i).blockedBy.exists(b => not(isFinished(works.get(b).status)))

  var works: Id -> Ticket

  // ---- properties ----

  val allTargetsExist = works.keys().forall(i => KINDS.forall(k => targets(works.get(i), k).subseteq(works.keys())))

  // A cycle is a set of Works each pointing into the set itself.
  val noCycle = KINDS.forall(k => works.keys().powerset().forall(ws =>
    ws != Set() implies ws.exists(i => targets(works.get(i), k).intersect(ws) == Set())))

  // ---- actions ----

  action init = works' = Map()

  action create(i: Id): bool = all {
    not(i.in(works.keys())),
    works' = works.put(i, NEW_TICKET),
  }

  // The whole ticket is submitted; one that would break the rules is
  // refused and nothing changes.
  def accepts(i: Id, t: Ticket): bool = and {
    not(isFinished(works.get(i).status)) or not(isFinished(t.status)),
    isWellFormed(works.set(i, t)),
  }

  action apply(i: Id, t: Ticket): bool = all {
    i.in(works.keys()),
    accepts(i, t),
    works' = works.set(i, t),
  }

  action applyRefused(i: Id, t: Ticket): bool = all {
    i.in(works.keys()),
    not(accepts(i, t)),
    works' = works,
  }

  action step = {
    nondet i = IDS.oneOf()
    nondet status = STATUSES.oneOf()
    nondet blockers = IDS.powerset().oneOf()
    nondet origins = IDS.powerset().oneOf()
    val t = { status: status, blockedBy: blockers, derivedFrom: origins }
    any { create(i), apply(i, t), applyRefused(i, t) }
  }

  // ---- scenarios ----

  pure def blockedBy(s: Status, bs: Set[Id]): Ticket = { ...NEW_TICKET, status: s, blockedBy: bs }

  run blockedUntilTheBlockerFinishesTest =
    init.then(create("a")).then(create("b"))
      .then(apply("b", blockedBy(Backlog, Set("a"))))
      .expect(isBlocked(works, "b"))
      .then(apply("a", blockedBy(Closed, Set())))
      .expect(not(isBlocked(works, "b")))
      .then(apply("a", blockedBy(ToDo, Set())))
      .expect(isBlocked(works, "b"))

  run applyRefusesACycleTest =
    init.then(create("a")).then(create("b"))
      .then(apply("b", blockedBy(Backlog, Set("a"))))
      .expect(not(isWellFormed(works.set("a", blockedBy(Backlog, Set("b"))))))

  run applyRefusesAMissingTargetTest =
    init.then(create("a"))
      .expect(not(isWellFormed(works.set("a", blockedBy(Backlog, Set("z"))))))
}
