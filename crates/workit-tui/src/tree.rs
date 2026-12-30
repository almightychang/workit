//! The Works around a Work along one kind of relation: those right before
//! it gathered into it, and those after it as a tree below. Relations can
//! join again, so each Work is drawn once, at the nearest place it is met.

use std::collections::{BTreeMap, BTreeSet};

use workit_core::WorkId;
use workit_protocol::Line;

/// Reads the Works that come right before a Work along one kind of relation.
pub type Earlier = fn(&Line) -> &[WorkId];

/// One row of the graph.
#[derive(Debug, PartialEq)]
pub struct Node<'a> {
    /// The lines drawn before the Work, such as "├ " or "│  └─ ".
    pub branches: String,
    pub line: &'a Line,
}

/// A Work's graph: each kind of relation it is drawn along, by name, with
/// its Works; a kind with none is left out.
pub fn graph<'a>(lines: &'a [Line], root: &WorkId) -> Vec<(&'static str, Vec<Node<'a>>)> {
    let kinds: [(&str, Earlier); 2] = [("History", |line| &line.derives_from), ("Dependencies", |line| &line.blocked_by)];
    let around = kinds.into_iter().map(|(name, earlier)| (name, around(lines, root, earlier)));
    around.filter(|(_, nodes)| !nodes.is_empty()).collect()
}

/// The Works right before `root` read by `earlier`, bracketed into it, then
/// `root`, then every Work after it as a tree; empty when there are none.
pub fn around<'a>(lines: &'a [Line], root: &WorkId, earlier: Earlier) -> Vec<Node<'a>> {
    let works: BTreeMap<&WorkId, &Line> = lines.iter().map(|line| (&line.id, line)).collect();
    let Some(&here) = works.get(root) else { return Vec::new() };
    let by_title = |mut ids: Vec<&'a Line>| {
        ids.sort_by_key(|line| &line.title);
        ids
    };
    let before = by_title(earlier(here).iter().filter_map(|id| works.get(id).copied()).collect());
    let after = |id: &WorkId| by_title(lines.iter().filter(|line| earlier(line).iter().any(|parent| parent == id)).collect());
    let below = placed(here, &before, after);
    if before.is_empty() && below.is_empty() {
        return Vec::new();
    }

    let gathered = before.iter().enumerate().map(|(at, line)| Node { branches: (if at == 0 { "┌ " } else { "├ " }).into(), line });
    let mut nodes: Vec<Node> = gathered.collect();
    nodes.push(Node { branches: (if before.is_empty() { "▶ " } else { "└▶" }).into(), line: here });
    hang(&mut nodes, &below, here, if before.is_empty() { "" } else { "  " });
    nodes
}

/// Draws the Works placed below `parent`, and theirs under them, each line
/// of branches starting with `under`.
fn hang<'a>(nodes: &mut Vec<Node<'a>>, below: &BTreeMap<&WorkId, Vec<&'a Line>>, parent: &Line, under: &str) {
    let children = below.get(&parent.id).map_or(&[][..], Vec::as_slice);
    for (at, child) in children.iter().enumerate() {
        let last = at + 1 == children.len();
        nodes.push(Node { branches: format!("{under}{}", if last { "└─ " } else { "├─ " }), line: child });
        hang(nodes, below, child, &format!("{under}{}", if last { "   " } else { "│  " }));
    }
}

/// Each Work after `root`, however far, placed under the Work it is first
/// met from, nearest first; the Works before it are placed nowhere.
fn placed<'a>(root: &'a Line, before: &[&Line], after: impl Fn(&WorkId) -> Vec<&'a Line>) -> BTreeMap<&'a WorkId, Vec<&'a Line>> {
    let mut met: BTreeSet<&WorkId> = before.iter().map(|line| &line.id).chain([&root.id]).collect();
    let mut below: BTreeMap<&WorkId, Vec<&Line>> = BTreeMap::new();
    let mut reached = vec![root];
    while !reached.is_empty() {
        let mut next = Vec::new();
        for parent in reached {
            for child in after(&parent.id).into_iter().filter(|child| met.insert(&child.id)) {
                below.entry(&parent.id).or_default().push(child);
                next.push(child);
            }
        }
        reached = next;
    }
    below
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(id: &str, derives_from: &[&str]) -> Line {
        Line {
            id: id.into(),
            project: "p".into(),
            status: workit_core::work::Status::Queued,
            title: id.into(),
            blocked: false,
            blocked_by: Vec::new(),
            derives_from: derives_from.iter().map(|id| (*id).into()).collect(),
            workspace: None,
            conversation: false,
            agent: None,
            shells: Vec::new(),
            inbox: None,
            threads: Vec::new(),
        }
    }

    fn drawn(nodes: &[Node]) -> Vec<String> {
        nodes.iter().map(|node| format!("{}{}", node.branches, node.line.id)).collect()
    }

    #[test]
    fn the_works_before_gather_into_the_work_and_those_after_hang_below_it() {
        let lines = [
            work("a", &[]),
            work("b", &["a"]),
            work("sibling", &["a"]),
            work("c", &["b"]),
            work("d", &["b"]),
            work("e", &["c"]),
            work("other", &[]),
        ];
        assert_eq!(drawn(&around(&lines, &"b".into(), |line| &line.derives_from)), ["┌ a", "└▶b", "  ├─ c", "  │  └─ e", "  └─ d"]);
        assert_eq!(drawn(&around(&lines, &"a".into(), |line| &line.derives_from)), ["▶ a", "├─ b", "│  ├─ c", "│  │  └─ e", "│  └─ d", "└─ sibling"]);
    }

    #[test]
    fn a_work_with_many_before_it_is_drawn_once() {
        let lines = [work("a", &[]), work("b", &[]), work("c", &[]), work("d", &["a", "b", "c"])];
        assert_eq!(drawn(&around(&lines, &"d".into(), |line| &line.derives_from)), ["┌ a", "├ b", "├ c", "└▶d"]);
    }

    #[test]
    fn a_work_met_again_after_is_drawn_once_where_it_is_nearest() {
        let lines = [work("a", &[]), work("b", &["a"]), work("c", &["a", "b"]), work("d", &["c"])];
        assert_eq!(drawn(&around(&lines, &"a".into(), |line| &line.derives_from)), ["▶ a", "├─ b", "└─ c", "   └─ d"]);
    }

    #[test]
    fn a_work_alone_has_no_graph() {
        assert_eq!(around(&[work("a", &[])], &"a".into(), |line| &line.derives_from), []);
    }
}
