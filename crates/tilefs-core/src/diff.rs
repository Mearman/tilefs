//! Comparison of two scans by path.

use crate::entry::Kind;
use crate::tree::{NodeId, Tree};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub kind: ChangeKind,
    pub before: u64,
    pub after: u64,
}

fn sizes(tree: &Tree) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for id in 1..tree.nodes.len() as NodeId {
        let n = tree.node(id);
        if n.kind == Kind::File {
            let rel = tree.path_of(id);
            // Drop the root's own name so two scans of differently named roots compare.
            let rel = rel
                .strip_prefix(&tree.path_of(Tree::ROOT))
                .unwrap_or(&rel)
                .trim_start_matches('/')
                .to_owned();
            map.insert(rel, n.physical);
        }
    }
    map
}

/// Files that differ between `a` and `b` by physical size, sorted by path.
pub fn diff(a: &Tree, b: &Tree) -> Vec<Change> {
    let (sa, sb) = (sizes(a), sizes(b));
    let mut out = Vec::new();
    for (path, &before) in &sa {
        match sb.get(path) {
            None => out.push(Change {
                path: path.clone(),
                kind: ChangeKind::Removed,
                before,
                after: 0,
            }),
            Some(&after) if after != before => {
                out.push(Change {
                    path: path.clone(),
                    kind: ChangeKind::Changed,
                    before,
                    after,
                });
            }
            Some(_) => {}
        }
    }
    for (path, &after) in &sb {
        if !sa.contains_key(path) {
            out.push(Change {
                path: path.clone(),
                kind: ChangeKind::Added,
                before: 0,
                after,
            });
        }
    }
    out.sort_by(|x, y| x.path.cmp(&y.path));
    out
}
