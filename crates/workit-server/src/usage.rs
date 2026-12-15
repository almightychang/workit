//! What sandboxes use: CPU and memory of their processes, read from /proc
//! every few seconds, and the disk their workspaces take, walked in the
//! background every few minutes since a large folder takes long to walk.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const PROCESSES_EVERY: Duration = Duration::from_secs(5);
const DISKS_EVERY: Duration = Duration::from_secs(5 * 60);
/// Clock ticks per second in /proc's CPU times, fixed by Linux.
const TICKS: f64 = 100.0;

/// A process tree's use: percent of one CPU since the last reading, none
/// on the first, and bytes of memory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Use {
    pub cpu: Option<u16>,
    pub memory: u64,
}

#[derive(Default)]
pub struct Meter {
    read_at: Option<Instant>,
    /// Each tree's CPU ticks at the last reading, by the pid at its root.
    ticks: BTreeMap<u32, u64>,
    uses: BTreeMap<u32, Use>,
    walked_at: Option<Instant>,
    disks: Arc<Mutex<BTreeMap<String, u64>>>,
}

impl Meter {
    /// The use of each process tree rooted at `roots`, read again once the
    /// last reading is old.
    pub fn processes(&mut self, roots: &[u32]) -> &BTreeMap<u32, Use> {
        let stale = self.read_at.is_none_or(|at| at.elapsed() >= PROCESSES_EVERY);
        if stale || roots.iter().any(|root| !self.uses.contains_key(root)) {
            let since = self.read_at.map(|at| at.elapsed().as_secs_f64());
            let table = read_processes();
            let mut ticks = BTreeMap::new();
            self.uses = roots
                .iter()
                .map(|&root| {
                    let tree = descendants(&table, root);
                    let total: u64 = tree.iter().map(|pid| table[pid].ticks).sum();
                    let memory = tree.iter().map(|pid| memory_of(*pid)).sum();
                    let cpu = match (since, self.ticks.get(&root)) {
                        (Some(seconds), Some(before)) if seconds > 0.0 => {
                            Some((total.saturating_sub(*before) as f64 / TICKS / seconds * 100.0).round() as u16)
                        }
                        _ => None,
                    };
                    ticks.insert(root, total);
                    (root, Use { cpu, memory })
                })
                .collect();
            self.ticks = ticks;
            self.read_at = Some(Instant::now());
        }
        &self.uses
    }

    /// The bytes each folder took when last walked; starts a walk in the
    /// background once that is old.
    pub fn disks(&mut self, folders: Vec<String>) -> BTreeMap<String, u64> {
        if self.walked_at.is_none_or(|at| at.elapsed() >= DISKS_EVERY) {
            self.walked_at = Some(Instant::now());
            let disks = Arc::clone(&self.disks);
            thread::spawn(move || {
                let walked = folders.into_iter().map(|folder| (size(Path::new(&folder)), folder)).map(|(size, folder)| (folder, size));
                let walked: BTreeMap<String, u64> = walked.collect();
                *disks.lock().expect("a walk does not panic holding the sizes") = walked;
            });
        }
        self.disks.lock().expect("a walk does not panic holding the sizes").clone()
    }
}

struct Process {
    parent: u32,
    ticks: u64,
}

fn read_processes() -> BTreeMap<u32, Process> {
    let Ok(entries) = fs::read_dir("/proc") else { return BTreeMap::new() };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| Some((pid, parse_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)?)))
        .collect()
}

/// Reads the parent and CPU ticks from a /proc stat line, whose second
/// field, the command name, may hold spaces and parentheses.
fn parse_stat(stat: &str) -> Option<Process> {
    let fields: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    let number = |at: usize| fields.get(at)?.parse::<u64>().ok();
    Some(Process { parent: number(1)? as u32, ticks: number(11)? + number(12)? })
}

/// The process and every process above it, up to the first.
pub fn ancestry(pid: u32) -> Vec<u32> {
    let parent = |pid: u32| Some(parse_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)?.parent);
    std::iter::successors(Some(pid), |pid| parent(*pid).filter(|parent| *parent != 0)).collect()
}

fn descendants(table: &BTreeMap<u32, Process>, root: u32) -> Vec<u32> {
    let mut tree: Vec<u32> = table.contains_key(&root).then_some(root).into_iter().collect();
    let mut at = 0;
    while let Some(&parent) = tree.get(at) {
        tree.extend(table.iter().filter(|(_, process)| process.parent == parent).map(|(pid, _)| *pid));
        at += 1;
    }
    tree
}

fn memory_of(pid: u32) -> u64 {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let kilobytes = status.lines().find_map(|line| line.strip_prefix("VmRSS:")).and_then(|rest| rest.trim().strip_suffix("kB"));
    kilobytes.and_then(|kb| kb.trim().parse::<u64>().ok()).unwrap_or(0) * 1024
}

/// The bytes a folder's files take on disk, without following links.
fn size(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else { return 0 };
    let own = metadata.blocks() * 512;
    if !metadata.is_dir() {
        return own;
    }
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    own + entries.map(|entry| size(&entry.path())).sum::<u64>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stat_line_is_read_past_a_command_name_with_spaces_and_parentheses() {
        let stat = "4242 (a (b) c) S 7 4242 4242 0 -1 4194304 100 0 0 0 30 12 0 0 20 0 1 0 5 1000 200";
        let process = parse_stat(stat).unwrap();
        assert_eq!((process.parent, process.ticks), (7, 42));
    }

    #[test]
    fn a_tree_holds_the_root_and_everything_it_started() {
        let table = BTreeMap::from([
            (1, Process { parent: 0, ticks: 0 }),
            (10, Process { parent: 1, ticks: 0 }),
            (11, Process { parent: 10, ticks: 0 }),
            (12, Process { parent: 11, ticks: 0 }),
            (20, Process { parent: 1, ticks: 0 }),
        ]);
        let mut tree = descendants(&table, 10);
        tree.sort();
        assert_eq!(tree, [10, 11, 12]);
    }
}
