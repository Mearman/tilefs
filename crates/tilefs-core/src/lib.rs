//! Scanning, size accounting and the tree model for tilefs.
//!
//! No terminal, no async runtime and no global state: every input and output is plain data,
//! and the report types carry a schema version.

mod diff;
mod entry;
#[cfg(target_os = "macos")]
mod macos;
mod report;
mod scan;
mod store;
mod tree;
mod volume;
mod walker;

pub use diff::{Change, ChangeKind, diff};
pub use entry::{EntryFlags, Kind, RawEntry};
pub use report::{Item, Reconciliation, Report, SCHEMA_VERSION, report, top_dirs, top_files};
pub use scan::{
    Incremental, Mode, Scan, ScanOptions, ScanStats, Scope, Unreadable, scan, scan_incremental,
};
pub use store::{Load, RACY_SECONDS, STORE_VERSION, Segment, Store};
pub use tree::{Node, NodeId, Tree};
pub use volume::{VolumeUsage, volume_usage};
pub use walker::{PortableWalker, Walker, native_walker};
