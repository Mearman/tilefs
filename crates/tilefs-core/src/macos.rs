//! macOS bulk walker: `getattrlistbulk(2)` returns many entries and their attributes per call.

use crate::entry::{EntryFlags, Kind, RawEntry};
use crate::walker::Walker;
use std::ffi::{CStr, CString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

#[repr(C)]
struct AttrList {
    bitmapcount: u16,
    reserved: u16,
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

unsafe extern "C" {
    fn getattrlistbulk(
        dirfd: libc::c_int,
        alist: *mut AttrList,
        buf: *mut libc::c_void,
        size: libc::size_t,
        options: u64,
    ) -> libc::c_int;
}

const ATTR_BIT_MAP_COUNT: u16 = 5;
const ATTR_CMN_NAME: u32 = 0x1;
const ATTR_CMN_DEVID: u32 = 0x2;
const ATTR_CMN_OBJTYPE: u32 = 0x8;
const ATTR_CMN_MODTIME: u32 = 0x400;
const ATTR_CMN_FLAGS: u32 = 0x0004_0000;
const ATTR_CMN_FILEID: u32 = 0x0200_0000;
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
const ATTR_FILE_LINKCOUNT: u32 = 0x1;
const ATTR_FILE_ALLOCSIZE: u32 = 0x4;
const ATTR_FILE_DATALENGTH: u32 = 0x200;
const FSOPT_PACK_INVAL_ATTRS: u64 = 0x8;
const VREG: u32 = 1;
const VDIR: u32 = 2;
const VLNK: u32 = 5;
const SF_FIRMLINK: u32 = 0x0080_0000;
const SF_DATALESS: u32 = 0x4000_0000;
const UF_COMPRESSED: u32 = 0x20;

#[derive(Default)]
pub struct BulkWalker {
    calls: AtomicU64,
}

/// Sequential reader over one packed record; every field is 4-byte aligned from the record start
/// and its sizes follow `getattrlist(2)`.
struct Rec<'a> {
    b: &'a [u8],
    off: usize,
}

impl Rec<'_> {
    fn align(&mut self) {
        self.off = (self.off + 3) & !3;
    }
    fn u32(&mut self) -> u32 {
        self.align();
        let v = u32::from_ne_bytes(self.b[self.off..self.off + 4].try_into().expect("4 bytes"));
        self.off += 4;
        v
    }
    fn i64(&mut self) -> i64 {
        self.align();
        let v = i64::from_ne_bytes(self.b[self.off..self.off + 8].try_into().expect("8 bytes"));
        self.off += 8;
        v
    }
}

impl Walker for BulkWalker {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<RawEntry>> {
        let c = CString::new(dir.as_os_str().as_bytes())
            .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
        self.calls.fetch_add(1, Ordering::Relaxed);
        // SAFETY: `c` is a valid NUL-terminated path.
        let fd = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let result = self.read_fd(fd);
        self.calls.fetch_add(1, Ordering::Relaxed);
        // SAFETY: `fd` was opened above and is closed exactly once.
        unsafe { libc::close(fd) };
        result
    }

    fn device_of(&self, path: &Path) -> io::Result<u64> {
        use std::os::unix::fs::MetadataExt;
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(std::fs::symlink_metadata(path)?.dev())
    }

    fn stat(&self, path: &Path) -> io::Result<RawEntry> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(crate::walker::entry_from_metadata(
            Vec::new(),
            &std::fs::symlink_metadata(path)?,
        ))
    }

    fn syscalls(&self) -> u64 {
        self.calls.load(Ordering::Relaxed)
    }
}

impl BulkWalker {
    fn read_fd(&self, fd: libc::c_int) -> io::Result<Vec<RawEntry>> {
        let mut al = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_ERROR
                | ATTR_CMN_NAME
                | ATTR_CMN_DEVID
                | ATTR_CMN_OBJTYPE
                | ATTR_CMN_MODTIME
                | ATTR_CMN_FLAGS
                | ATTR_CMN_FILEID,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE | ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };
        let mut buf = vec![0u8; 128 * 1024];
        let mut out = Vec::new();
        loop {
            self.calls.fetch_add(1, Ordering::Relaxed);
            // SAFETY: `buf` is valid for `buf.len()` bytes and `al` is a fully initialised list.
            let n = unsafe {
                getattrlistbulk(
                    fd,
                    &mut al,
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    FSOPT_PACK_INVAL_ATTRS,
                )
            };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            if n == 0 {
                return Ok(out);
            }
            let mut start = 0usize;
            for _ in 0..n {
                let len =
                    u32::from_ne_bytes(buf[start..start + 4].try_into().expect("4 bytes")) as usize;
                out.push(parse_record(&buf[start..start + len]));
                start += len;
            }
        }
    }
}

/// Decodes one packed record. Fields appear in attribute-bit order within each group, and with
/// `FSOPT_PACK_INVAL_ATTRS` a field that is not returned still occupies its slot, so the
/// returned-attributes bitmap decides what is meaningful, not what is present.
fn parse_record(rec: &[u8]) -> RawEntry {
    let mut r = Rec { b: rec, off: 4 };
    let ret_common = r.u32();
    let _ret_vol = r.u32();
    let _ret_dir = r.u32();
    let ret_file = r.u32();
    let _ret_fork = r.u32();
    let error = if ret_common & ATTR_CMN_ERROR != 0 {
        r.u32()
    } else {
        0
    };
    let (mut name_ref_at, mut name_off, mut name_len) = (0, 0i32, 0usize);
    if ret_common & ATTR_CMN_NAME != 0 {
        r.align();
        name_ref_at = r.off;
        name_off = r.u32() as i32;
        name_len = r.u32() as usize;
    }
    let dev = if ret_common & ATTR_CMN_DEVID != 0 {
        r.u32()
    } else {
        0
    };
    let objtype = if ret_common & ATTR_CMN_OBJTYPE != 0 {
        r.u32()
    } else {
        0
    };
    let mtime_sec = if ret_common & ATTR_CMN_MODTIME != 0 {
        let sec = r.i64();
        let _nsec = r.i64();
        sec
    } else {
        0
    };
    let st_flags = if ret_common & ATTR_CMN_FLAGS != 0 {
        r.u32()
    } else {
        0
    };
    let id = if ret_common & ATTR_CMN_FILEID != 0 {
        r.i64()
    } else {
        0
    };
    let nlink = if ret_file & ATTR_FILE_LINKCOUNT != 0 {
        r.u32()
    } else {
        1
    };
    let alloc = if ret_file & ATTR_FILE_ALLOCSIZE != 0 {
        r.i64()
    } else {
        0
    };
    let data_len = if ret_file & ATTR_FILE_DATALENGTH != 0 {
        r.i64()
    } else {
        0
    };

    let name_start = (name_ref_at as isize + name_off as isize) as usize;
    let raw = &rec[name_start..name_start + name_len];
    let name =
        CStr::from_bytes_until_nul(raw).map_or_else(|_| raw.to_vec(), |c| c.to_bytes().to_vec());

    let kind = match objtype {
        VREG => Kind::File,
        VDIR => Kind::Dir,
        VLNK => Kind::Symlink,
        _ => Kind::Other,
    };
    let mut flags = 0;
    if st_flags & SF_FIRMLINK != 0 {
        flags |= EntryFlags::FIRMLINK;
    }
    if st_flags & SF_DATALESS != 0 {
        flags |= EntryFlags::DATALESS;
    }
    if st_flags & UF_COMPRESSED != 0 {
        flags |= EntryFlags::COMPRESSED;
    }
    let is_file = kind == Kind::File;
    RawEntry {
        name,
        kind,
        physical: if is_file && ret_file & ATTR_FILE_ALLOCSIZE != 0 {
            alloc.max(0) as u64
        } else {
            0
        },
        logical: if is_file && ret_file & ATTR_FILE_DATALENGTH != 0 {
            data_len.max(0) as u64
        } else {
            0
        },
        dev: if ret_common & ATTR_CMN_DEVID != 0 {
            u64::from(dev)
        } else {
            0
        },
        id: if ret_common & ATTR_CMN_FILEID != 0 {
            id as u64
        } else {
            0
        },
        nlink: if is_file && ret_file & ATTR_FILE_LINKCOUNT != 0 {
            nlink
        } else {
            1
        },
        flags: EntryFlags(flags),
        mtime: mtime_sec,
        error: (ret_common & ATTR_CMN_ERROR != 0 && error != 0).then_some(error as i32),
    }
}
