//! A Work's lineage drawn as a tree: every Work that comes before it and
//! every Work that comes after it along one kind of relation, from the
//! earliest down. Relations can join again, so a Work met a second time is
//! marked and not followed further.

use std::collections::{BTreeMap, BTreeSet};

use workit_protocol::Line;

/// Reads the Works that come right before a Work along one kind of relation.
pub type Earlier = fn(&Line) -> &[String];

/// One row of the tree.
#[derive(Debug, PartialEq)]
pub struct Node<'a> {
    /// The branch lines drawn before the Work, such as "│  └─ ".
    pub branches: String,
    pub line: &'a Line,
    /// Drawn already higher up, so its own branches are left out here.
    pub again: bool,
}

/// A Work's graph: each kind of relation it is drawn along, by name, with
/// its tree; a kind with no tree is left out.
pub fn graph<'a>(lines: &'a [Line], root: &str) -> Vec<(&'static str, Vec<Node<'a>>)> {
    let kinds: [(&str, Earlier); 2] = [("History", |line| &line.derives_from), ("Dependencies", |line| &line.blocked_by)];
    let trees = kinds.into_iter().map(|(name, earlier)| (name, lineage(lines, root, earlier)));
    trees.filter(|(_, nodes)| !nodes.is_empty()).collect()
}

/// The tree around `focus`, a Work's earlier Works read by `earlier`;
/// empty when nothing comes before or after it.
pub fn lineage<'a>(lines: &'a [Line], focus: &str, earlier: Earlier) -> Vec<Node<'a>> {
    let works: BTreeMap<&str, &Line> = lines.iter().map(|line| (line.id.as_str(), line)).collect();
    let Some(focus) = works.get(focus).map(|line| line.id.as_str()) else { return Vec::new() };
    let parents = |id: &str| -> Vec<&'a str> {
        works.get(id).map_or(Vec::new(), |line| earlier(line).iter().filter_map(|id| Some(works.get(id.as_str())?.id.as_str())).collect())
    };
    let children = |id: &str| -> Vec<&'a str> {
        lines.iter().filter(|line| earlier(line).iter().any(|parent| parent == id)).map(|line| line.id.as_str()).collect()
    };
    let mut kin = reachable(focus, &parents);
    kin.extend(reachable(focus, &children));
    if kin.len() == 1 {
        return Vec::new();
    }
    let inside = |ids: Vec<&'a str>| -> Vec<&'a str> {
        let mut ids: Vec<&str> = ids.into_iter().filter(|id| kin.contains(id)).collect();
        ids.sort_by_key(|id| &works[id].title);
        ids
    };
    let roots = inside(kin.iter().copied().filter(|id| parents(id).iter().all(|parent| !kin.contains(parent))).collect());

    let mut nodes = Vec::new();
    let mut drawn = BTreeSet::new();
    let mut stack: Vec<(&str, String, String)> = roots.iter().rev().map(|id| (*id, String::new(), String::new())).collect();
    while let Some((id, branches, under)) = stack.pop() {
        let again = !drawn.insert(id);
        nodes.push(Node { branches, line: works[id], again });
        if again {
            continue;
        }
        let below = inside(children(id));
        for (at, child) in below.iter().enumerate().rev() {
            let last = at + 1 == below.len();
            let branch = format!("{under}{}", if last { "└─ " } else { "├─ " });
            stack.push((child, branch, format!("{under}{}", if last { "   " } else { "│  " })));
        }
    }
    nodes
}

/// The Work and every Work `next` leads to from it, however far.
fn reachable<'a>(from: &'a str, next: &dyn Fn(&str) -> Vec<&'a str>) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::from([from]);
    let mut queue = vec![from];
    while let Some(id) = queue.pop() {
        for found in next(id) {
            if seen.insert(found) {
                queue.push(found);
            }
        }
    }
    seen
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
            derives_from: derives_from.iter().map(|id| id.to_string()).collect(),
            workspace: None,
            conversation: false,
            agent: None,
            shells: Vec::new(),
            inbox: None,
            threads: Vec::new(),
        }
    }

    fn drawn(nodes: &[Node]) -> Vec<String> {
        nodes.iter().map(|node| format!("{}{}{}", node.branches, node.line.id, if node.again { " ↑" } else { "" })).collect()
    }

    #[test]
    fn the_tree_holds_what_came_before_and_after_and_leaves_out_unrelated_works() {
        let lines = [
            work("a", &[]),
            work("b", &["a"]),
            work("sibling", &["a"]),
            work("c", &["b"]),
            work("d", &["b"]),
            work("other", &[]),
        ];
        assert_eq!(drawn(&lineage(&lines, "b", |line| &line.derives_from)), ["a", "└─ b", "   ├─ c", "   └─ d"]);
    }

    #[test]
    fn a_work_reached_twice_is_marked_the_second_time_and_not_followed() {
        let lines = [work("a", &[]), work("b", &["a"]), work("c", &["a", "b"]), work("d", &["c"])];
        assert_eq!(drawn(&lineage(&lines, "a", |line| &line.derives_from)), ["a", "├─ b", "│  └─ c", "│     └─ d", "└─ c ↑"]);
    }

    #[test]
    fn a_work_alone_has_no_tree() {
        assert_eq!(lineage(&[work("a", &[])], "a", |line| &line.derives_from), []);
    }
}
