// A task is Active while its sandbox exists on disk: worktree, scratch and
// cache in one folder, the only place its sessions can write. Git keeps the
// rest, so `deactivate` can delete the whole folder and `activate` can bring
// it back. Status is never stored: Active means the folder exists, Running
// means the host holds the process.
module sandbox {
  type Id = str

  pure val IDS = Set("a", "b", "c")
  pure val LIMIT = 2

  // ---- git ----
  var resumable: Set[Id]      // a session id is recorded in the task

  // ---- disk and host ----
  var sandboxes: Id -> bool   // Active tasks; true when the worktree has uncommitted work
  var running: Set[Id]        // sessions the host holds

  // ---- what bypass paths leave behind ----
  var lost: Set[Id]           // uncommitted work deleted with its folder
  var strayDisk: bool         // something written outside every sandbox

  val active = sandboxes.keys()

  // Deleting a folder deletes its uncommitted work with it.
  pure def without(boxes: Id -> bool, i: Id): Id -> bool =
    boxes.keys().exclude(Set(i)).mapBy(j => boxes.get(j))
  def lostIfDeleted(i: Id): Set[Id] = if (sandboxes.get(i)) lost.union(Set(i)) else lost

  // ---- properties ----

  // Every running session can be resumed later.
  val runningIsResumable = running.subseteq(resumable)

  // The rest hold as long as only workit and confined agents act.
  val withinLimit = active.size() <= LIMIT
  val runningNeedsActive = running.subseteq(active)
  val noLoss = lost == Set()
  val allDiskOwned = not(strayDisk)

  // ---- workit ----

  action init = all {
    resumable' = Set(),
    sandboxes' = Map(),
    running' = Set(),
    lost' = Set(),
    strayDisk' = false,
  }

  // Creates the folder from the branch and resumes the recorded session, or starts one.
  action activate(i: Id): bool = all {
    not(i.in(active)),
    active.size() < LIMIT,
    sandboxes' = sandboxes.put(i, false),
    running' = running.union(Set(i)),
    resumable' = resumable.union(Set(i)),
    lost' = lost,
    strayDisk' = strayDisk,
  }

  // Stops the session first, so nothing writes after the check;
  // deletes the folder only when all work is in git.
  action deactivate(i: Id): bool = all {
    i.in(active),
    val clean = not(sandboxes.get(i))
    all {
      running' = running.exclude(Set(i)),
      sandboxes' = if (clean) without(sandboxes, i) else sandboxes,
      lost' = if (clean) lostIfDeleted(i) else lost,
      resumable' = resumable,
      strayDisk' = strayDisk,
    },
  }

  // ---- a confined agent, inside its sandbox ----

  action edit(i: Id): bool = all {
    i.in(running),
    i.in(active),
    sandboxes' = sandboxes.set(i, true),
    resumable' = resumable, running' = running, lost' = lost, strayDisk' = strayDisk,
  }

  action commit(i: Id): bool = all {
    i.in(running),
    i.in(active),
    sandboxes' = sandboxes.set(i, false),
    resumable' = resumable, running' = running, lost' = lost, strayDisk' = strayDisk,
  }

  // ---- the host dies: every session stops, the folders stay ----

  action hostDies = all {
    running' = Set(),
    resumable' = resumable, sandboxes' = sandboxes, lost' = lost, strayDisk' = strayDisk,
  }

  // ---- bypass paths ----

  // A person deletes a folder by hand; its process keeps running.
  action removeByHand(i: Id): bool = all {
    i.in(active),
    sandboxes' = without(sandboxes, i),
    lost' = lostIfDeleted(i),
    resumable' = resumable, running' = running, strayDisk' = strayDisk,
  }

  // An agent hands work to a daemon outside the sandbox, as Codex does
  // unless started with --no-daemon.
  action writeThroughDaemon(i: Id): bool = all {
    i.in(running),
    strayDisk' = true,
    resumable' = resumable, sandboxes' = sandboxes, running' = running, lost' = lost,
  }

  // ---- steps ----

  action workitStep = {
    nondet i = IDS.oneOf()
    any { activate(i), deactivate(i), edit(i), commit(i), hostDies }
  }

  action bypassStep = {
    nondet i = IDS.oneOf()
    any { removeByHand(i), writeThroughDaemon(i) }
  }

  action step = any { workitStep, bypassStep }
}
