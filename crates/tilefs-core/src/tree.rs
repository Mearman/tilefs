//! Arena tree: nodes in one `Vec`, names in one byte pool, a directory's children contiguous.

use crate::entry::{EntryFlags, Kind};

/// Index of a node in a [`Tree`].
pub type NodeId = u32;

/// One node. Sizes are the node's own bytes for files and the subtree total for directories
/// once [`Tree::finish`] has run; `own_physical` is zero for a hard-link duplicate.
#[derive(Clone, Debug)]
pub struct Node {
    pub name_off: u32,
    pub name_len: u32,
    pub parent: NodeId,
    pub first_child: NodeId,
    pub child_count: u32,
    pub kind: Kind,
    pub flags: EntryFlags,
    pub mtime: i64,
    pub own_physical: u64,
    pub own_logical: u64,
    pub physical: u64,
    pub logical: u64,
    pub entries: u64,
}

/// The fields of a node that come from the entry read off disk.
pub(crate) struct NodeInit {
    pub kind: Kind,
    pub flags: EntryFlags,
    pub mtime: i64,
    pub physical: u64,
    pub logical: u64,
}

#[derive(Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    names: Vec<u8>,
}

impl Tree {
    pub const ROOT: NodeId = 0;

    pub(crate) fn push(&mut self, name: &[u8], parent: NodeId, init: NodeInit) -> NodeId {
        let NodeInit {
            kind,
            flags,
            mtime,
            physical,
            logical,
        } = init;
        let id = NodeId::try_from(self.nodes.len()).expect("more than u32::MAX entries");
        let name_off = u32::try_from(self.names.len()).expect("name pool over 4 GiB");
        self.names.extend_from_slice(name);
        self.nodes.push(Node {
            name_off,
            name_len: u32::try_from(name.len()).expect("name over 4 GiB"),
            parent,
            first_child: 0,
            child_count: 0,
            kind,
            flags,
            mtime,
            own_physical: physical,
            own_logical: logical,
            physical,
            logical,
            entries: 1,
        });
        id
    }

    pub fn name(&self, id: NodeId) -> &[u8] {
        let n = &self.nodes[id as usize];
        &self.names[n.name_off as usize..(n.name_off + n.name_len) as usize]
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn children(&self, id: NodeId) -> std::ops::Range<NodeId> {
        let n = &self.nodes[id as usize];
        n.first_child..n.first_child + n.child_count
    }

    /// Display path from the scan root's name, lossy for non-UTF-8 bytes.
    pub fn path_of(&self, id: NodeId) -> String {
        let mut parts = Vec::new();
        let mut cur = id;
        loop {
            parts.push(String::from_utf8_lossy(self.name(cur)).into_owned());
            if cur == Self::ROOT {
                break;
            }
            cur = self.nodes[cur as usize].parent;
        }
        parts.reverse();
        let mut s = parts.remove(0);
        for p in parts {
            if !s.ends_with('/') {
                s.push('/');
            }
            s.push_str(&p);
        }
        s
    }

    /// Bytes of heap this tree holds, for the bytes-per-entry measurement.
    pub fn heap_bytes(&self) -> usize {
        self.nodes.capacity() * std::mem::size_of::<Node>() + self.names.capacity()
    }

    /// Adds every node's totals into its parent. Children always have larger ids than their
    /// parent, so one reverse pass is a post-order sum.
    pub(crate) fn finish(&mut self) {
        for i in (1..self.nodes.len()).rev() {
            let (p, phys, logi, ents) = {
                let n = &self.nodes[i];
                (n.parent as usize, n.physical, n.logical, n.entries)
            };
            let parent = &mut self.nodes[p];
            parent.physical += phys;
            parent.logical += logi;
            parent.entries += ents;
        }
    }
}
