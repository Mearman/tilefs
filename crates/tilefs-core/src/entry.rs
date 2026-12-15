//! Platform-neutral directory entry record produced by every [`crate::Walker`].

use serde::{Deserialize, Serialize};

/// The kind of a filesystem object. Symlinks and junctions are recorded, never followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

/// Packed per-entry flags. Plain bits so the record stays `Copy` and serialisable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryFlags(pub u8);

impl EntryFlags {
    /// A macOS firmlink: a directory that is a second path to a directory on another volume.
    pub const FIRMLINK: u8 = 1;
    /// A cloud placeholder whose content is not local; counted as zero physical bytes, never read.
    pub const DATALESS: u8 = 2;
    /// Transparently compressed content.
    pub const COMPRESSED: u8 = 4;
    /// A directory on another filesystem that the scan did not enter.
    pub const MOUNT_SKIPPED: u8 = 8;
    /// A file whose physical bytes were already counted through another hard link.
    pub const LINK_DUPLICATE: u8 = 16;

    pub fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
}

/// One entry as read from a directory, before it is placed in a tree.
///
/// `name` is raw bytes (`OsStr` bytes on Unix, WTF-8 on Windows) so snapshots move between
/// platforms. `dev` and `id` identify the object for hard-link and mount-boundary decisions.
/// `error` carries the platform error code when the entry's own metadata could not be read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawEntry {
    pub name: Vec<u8>,
    pub kind: Kind,
    pub physical: u64,
    pub logical: u64,
    pub dev: u64,
    pub id: u64,
    pub nlink: u32,
    pub flags: EntryFlags,
    pub mtime: i64,
    pub error: Option<i32>,
}
