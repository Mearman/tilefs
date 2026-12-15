//! Versioned, serialisable summaries of a scan. These are the contract the front-ends use.

use crate::scan::{Scan, ScanStats, Unreadable};
use crate::tree::{NodeId, Tree};
use crate::volume::VolumeUsage;
use serde::{Deserialize, Serialize};

/// Bumped on any incompatible change to the report types.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    pub kind: String,
    pub physical: u64,
    pub logical: u64,
    pub entries: u64,
}

/// `volume_used = scanned_physical + unattributed`; `unattributed` is negative when the scan
/// counted more than the volume reports (shared APFS space, firmlinked trees).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reconciliation {
    pub volume_capacity: u64,
    pub volume_used: u64,
    pub scanned_physical: u64,
    pub unattributed: i128,
    pub unreadable_paths: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub root: String,
    pub physical: u64,
    pub logical: u64,
    pub stats: ScanStats,
    pub unreadable: Vec<Unreadable>,
    pub reconciliation: Option<Reconciliation>,
}

pub fn report(scan: &Scan, volume: Option<VolumeUsage>) -> Report {
    let root = scan.tree.node(Tree::ROOT);
    let reconciliation = volume.map(|v| Reconciliation {
        volume_capacity: v.capacity,
        volume_used: v.used,
        scanned_physical: root.physical,
        unattributed: i128::from(v.used) - i128::from(root.physical),
        unreadable_paths: scan.unreadable.len(),
    });
    Report {
        schema_version: SCHEMA_VERSION,
        root: scan.tree.path_of(Tree::ROOT),
        physical: root.physical,
        logical: root.logical,
        stats: scan.stats.clone(),
        unreadable: scan.unreadable.clone(),
        reconciliation,
    }
}

fn item(tree: &Tree, id: NodeId) -> Item {
    let n = tree.node(id);
    Item {
        path: tree.path_of(id),
        kind: format!("{:?}", n.kind).to_lowercase(),
        physical: n.physical,
        logical: n.logical,
        entries: n.entries,
    }
}

/// The `n` largest files by physical size, ties broken by path so output is reproducible.
pub fn top_files(tree: &Tree, n: usize) -> Vec<Item> {
    let mut ids: Vec<NodeId> = (0..tree.nodes.len() as NodeId)
        .filter(|&i| tree.node(i).kind == crate::Kind::File)
        .collect();
    ids.sort_by(|&a, &b| {
        tree.node(b)
            .physical
            .cmp(&tree.node(a).physical)
            .then_with(|| tree.name(a).cmp(tree.name(b)))
    });
    ids.truncate(n);
    ids.into_iter().map(|i| item(tree, i)).collect()
}

/// The `n` largest directories below the root (the root itself is excluded).
pub fn top_dirs(tree: &Tree, n: usize) -> Vec<Item> {
    let mut ids: Vec<NodeId> = (1..tree.nodes.len() as NodeId)
        .filter(|&i| tree.node(i).kind == crate::Kind::Dir)
        .collect();
    ids.sort_by(|&a, &b| {
        tree.node(b)
            .physical
            .cmp(&tree.node(a).physical)
            .then_with(|| tree.path_of(a).cmp(&tree.path_of(b)))
    });
    ids.truncate(n);
    ids.into_iter().map(|i| item(tree, i)).collect()
}
