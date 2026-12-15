//! Volume capacity, for the reconciliation line.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeUsage {
    pub capacity: u64,
    pub used: u64,
}

/// Capacity and used bytes of the filesystem holding `path`, or `None` where unsupported.
#[cfg(unix)]
pub fn volume_usage(path: &Path) -> Option<VolumeUsage> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `st` is a properly sized out parameter.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frsize = st.f_frsize as u64;
    let capacity = st.f_blocks as u64 * frsize;
    let free = st.f_bfree as u64 * frsize;
    Some(VolumeUsage {
        capacity,
        used: capacity.saturating_sub(free),
    })
}

#[cfg(not(unix))]
pub fn volume_usage(_path: &Path) -> Option<VolumeUsage> {
    None
}
