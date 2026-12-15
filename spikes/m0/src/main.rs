//! Milestone 0 spike. Measures, on the host it runs on, the work done by a
//! `getattrlistbulk` walk against an `lstat`-per-entry walk, and probes
//! `ATTR_DIR_ALLOCSIZE` on directories. It also generates a seeded fixture tree.
//! Output is one JSON object per run on stdout. Not product code.

use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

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
    fn getattrlistbulk(dirfd: libc::c_int, alist: *mut AttrList, buf: *mut libc::c_void, size: libc::size_t, options: u64) -> libc::c_int;
    fn getattrlist(path: *const libc::c_char, alist: *mut AttrList, buf: *mut libc::c_void, size: libc::size_t, options: libc::c_ulong) -> libc::c_int;
}

const ATTR_BIT_MAP_COUNT: u16 = 5;
const ATTR_CMN_NAME: u32 = 0x1;
const ATTR_CMN_OBJTYPE: u32 = 0x8;
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
const ATTR_DIR_ALLOCSIZE: u32 = 0x8;
const ATTR_FILE_ALLOCSIZE: u32 = 0x4;
const ATTR_FILE_DATALENGTH: u32 = 0x200;
const FSOPT_PACK_INVAL_ATTRS: u64 = 0x8;
const VREG: u32 = 1;
const VDIR: u32 = 2;

#[derive(Default)]
struct Counts {
    entries: u64,
    dirs: u64,
    files: u64,
    errors: u64,
    alloc: u64,
    logical: u64,
    calls_open: u64,
    calls_list: u64,
    calls_stat: u64,
}

fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_ne_bytes(b[o..o + 4].try_into().unwrap())
}
fn rd64(b: &[u8], o: usize) -> i64 {
    i64::from_ne_bytes(b[o..o + 8].try_into().unwrap())
}

fn bulk_walk(root: &Path, c: &mut Counts) {
    let mut stack = vec![root.to_path_buf()];
    let mut buf = vec![0u8; 256 * 1024];
    while let Some(dir) = stack.pop() {
        let cpath = CString::new(dir.as_os_str().as_bytes()).unwrap();
        c.calls_open += 1;
        let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY) };
        if fd < 0 {
            c.errors += 1;
            continue;
        }
        let mut al = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_NAME | ATTR_CMN_ERROR | ATTR_CMN_OBJTYPE,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_ALLOCSIZE | ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };
        loop {
            c.calls_list += 1;
            let n = unsafe { getattrlistbulk(fd, &mut al, buf.as_mut_ptr().cast(), buf.len(), FSOPT_PACK_INVAL_ATTRS) };
            if n <= 0 {
                if n < 0 {
                    c.errors += 1;
                }
                break;
            }
            let mut off = 0usize;
            for _ in 0..n {
                let start = off;
                let len = rd32(&buf, off) as usize;
                off += 4;
                // attribute_set_t: five u32 bitmaps (common, vol, dir, file, fork).
                let ret_common = rd32(&buf, off);
                let ret_file = rd32(&buf, off + 12);
                off += 20;
                let mut err = 0;
                if ret_common & ATTR_CMN_ERROR != 0 {
                    err = rd32(&buf, off);
                    off += 4;
                }
                let mut name = String::new();
                if ret_common & ATTR_CMN_NAME != 0 {
                    let ref_off = rd32(&buf, off) as i32 as isize;
                    let p = (off as isize + ref_off) as usize;
                    name = CStr::from_bytes_until_nul(&buf[p..]).unwrap().to_string_lossy().into_owned();
                    off += 8;
                }
                let mut objtype = 0;
                if ret_common & ATTR_CMN_OBJTYPE != 0 {
                    objtype = rd32(&buf, off);
                    off += 4;
                }
                c.entries += 1;
                if err != 0 {
                    c.errors += 1;
                } else if objtype == VDIR {
                    c.dirs += 1;
                    stack.push(dir.join(&name));
                } else if objtype == VREG {
                    c.files += 1;
                    // Fields are 4-byte aligned from the start of the record.
                    if ret_file & ATTR_FILE_ALLOCSIZE != 0 {
                        let a = (off - start + 3) & !3;
                        c.alloc += rd64(&buf, start + a) as u64;
                        off = start + a + 8;
                    }
                    if ret_file & ATTR_FILE_DATALENGTH != 0 {
                        let a = (off - start + 3) & !3;
                        c.logical += rd64(&buf, start + a) as u64;
                    }
                }
                off = start + len;
            }
        }
        unsafe { libc::close(fd) };
    }
}

fn lstat_walk(root: &Path, c: &mut Counts) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        c.calls_open += 1;
        let Ok(rd) = std::fs::read_dir(&dir) else {
            c.errors += 1;
            continue;
        };
        c.calls_list += 1; // lower bound: one readdir batch per directory
        for e in rd {
            let Ok(e) = e else {
                c.errors += 1;
                continue;
            };
            let p = e.path();
            let cp = CString::new(p.as_os_str().as_bytes()).unwrap();
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            c.calls_stat += 1;
            if unsafe { libc::lstat(cp.as_ptr(), &mut st) } != 0 {
                c.errors += 1;
                continue;
            }
            c.entries += 1;
            match st.st_mode & libc::S_IFMT {
                libc::S_IFDIR => {
                    c.dirs += 1;
                    stack.push(p);
                }
                libc::S_IFREG => {
                    c.files += 1;
                    c.alloc += st.st_blocks as u64 * 512;
                    c.logical += st.st_size as u64;
                }
                _ => {}
            }
        }
    }
}

/// Requests ATTR_DIR_ALLOCSIZE for one directory and reports what the kernel says.
fn dir_allocsize_probe(path: &Path) -> String {
    let cp = CString::new(path.as_os_str().as_bytes()).unwrap();
    let mut al = AttrList {
        bitmapcount: ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: ATTR_CMN_RETURNED_ATTRS,
        volattr: 0,
        dirattr: ATTR_DIR_ALLOCSIZE,
        fileattr: 0,
        forkattr: 0,
    };
    let mut buf = [0u8; 128];
    let r = unsafe { getattrlist(cp.as_ptr(), &mut al, buf.as_mut_ptr().cast(), buf.len(), 0) };
    if r != 0 {
        return format!("{{\"path\":{:?},\"error\":{}}}", path, std::io::Error::last_os_error().raw_os_error().unwrap_or(0));
    }
    let ret_dir = rd32(&buf, 4 + 8);
    let value = if ret_dir & ATTR_DIR_ALLOCSIZE != 0 { rd64(&buf, 4 + 20) } else { -1 };
    format!("{{\"path\":{:?},\"returned\":{},\"value\":{}}}", path, ret_dir & ATTR_DIR_ALLOCSIZE != 0, value)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn generate(root: &Path, seed: u64, files: u64) {
    let mut rng = Rng(seed | 1);
    let mut dirs: Vec<PathBuf> = vec![root.to_path_buf()];
    std::fs::create_dir_all(root).unwrap();
    let ndirs = (files / 40).max(8);
    for i in 0..ndirs {
        let parent = dirs[(rng.next() % dirs.len() as u64) as usize].clone();
        let d = parent.join(format!("d{i:06}"));
        std::fs::create_dir(&d).unwrap();
        dirs.push(d);
    }
    let payload = vec![0x5au8; 16 * 1024];
    for i in 0..files {
        let d = &dirs[(rng.next() % dirs.len() as u64) as usize];
        // Log-normal-ish: 2^k bytes with k in 0..14, so many small and few larger files.
        let k = (rng.next() % 15) as u32;
        let size = (1usize << k).min(payload.len());
        std::fs::write(d.join(format!("f{i:08}")), &payload[..size]).unwrap();
    }
    // Hard link, symlink and an unreadable directory.
    let first = dirs[0].join("f00000000");
    if first.exists() {
        let _ = std::fs::hard_link(&first, dirs[0].join("hardlink-of-first"));
    }
    let _ = std::os::unix::fs::symlink("f00000000", dirs[0].join("symlink-to-first"));
    let locked = dirs[0].join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("hidden"), b"x").unwrap();
    let cp = CString::new(locked.as_os_str().as_bytes()).unwrap();
    unsafe { libc::chmod(cp.as_ptr(), 0) };
}

fn maxrss_bytes() -> u64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    ru.ru_maxrss as u64 // bytes on macOS
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(String::as_str).unwrap_or("");
    let root = PathBuf::from(args.get(2).cloned().unwrap_or_default());
    match mode {
        "gen" => {
            let seed: u64 = args[3].parse().unwrap();
            let files: u64 = args[4].parse().unwrap();
            generate(&root, seed, files);
            println!("{{\"mode\":\"gen\",\"files\":{files}}}");
        }
        "bulk" | "lstat" => {
            let mut c = Counts::default();
            let t = std::time::Instant::now();
            if mode == "bulk" { bulk_walk(&root, &mut c) } else { lstat_walk(&root, &mut c) }
            let wall = t.elapsed().as_secs_f64();
            let calls = c.calls_open + c.calls_list + c.calls_stat;
            println!(
                "{{\"mode\":\"{mode}\",\"entries\":{},\"dirs\":{},\"files\":{},\"errors\":{},\"alloc_bytes\":{},\"logical_bytes\":{},\"open_calls\":{},\"list_calls\":{},\"stat_calls\":{},\"syscalls_per_entry\":{:.4},\"maxrss_bytes\":{},\"wall_seconds_observation\":{:.3}}}",
                c.entries, c.dirs, c.files, c.errors, c.alloc, c.logical, c.calls_open, c.calls_list, c.calls_stat,
                calls as f64 / c.entries.max(1) as f64, maxrss_bytes(), wall
            );
        }
        "dirprobe" => {
            println!("{}", dir_allocsize_probe(&root));
            for e in std::fs::read_dir(&root).unwrap().flatten().take(3) {
                if e.path().is_dir() {
                    println!("{}", dir_allocsize_probe(&e.path()));
                }
            }
        }
        _ => eprintln!("usage: spike gen|bulk|lstat|dirprobe <root> [seed files]"),
    }
}
