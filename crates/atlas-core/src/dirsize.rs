//! How much is under a directory, fast enough to ask about every checkout of the machine at once: folders are listed
//! with their entries' metadata in one call (macOS `getattrlistbulk`), by a few threads at low disk priority.
//!
//! A size is the sum of the logical lengths of every name that is no folder, links as themselves and never followed: a
//! hard link or a clone counts each time it is named. What cannot be read, or vanishes mid-walk, counts as nothing.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

/// More threads than this do not list an SSD any faster, and each is one less for the person at the machine.
const MAX_WORKERS: usize = 8;

/// One entry of a folder.
pub(crate) struct Entry {
    pub name: std::ffi::OsString,
    pub dir: bool,
    pub link: bool,
    pub len: u64,
    /// Unix seconds, `None` when the system does not tell.
    pub modified: Option<u64>,
    pub accessed: Option<u64>,
}

/// The size of everything under each of `roots`, in their order.
pub fn sizes(roots: &[PathBuf]) -> Vec<u64> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    walk(roots, workers.min(MAX_WORKERS), &list)
}

/// The size of everything under `path`, on the calling thread.
pub fn size(path: &Path) -> u64 {
    walk(std::slice::from_ref(&path.to_path_buf()), 1, &list)[0]
}

struct Queue {
    folders: VecDeque<(PathBuf, usize)>,
    /// Folders taken and not yet listed: the walk is over when both are empty.
    busy: usize,
}

pub(crate) fn walk(
    roots: &[PathBuf],
    workers: usize,
    list: &(dyn Fn(&Path) -> io::Result<Vec<Entry>> + Sync),
) -> Vec<u64> {
    let totals: Vec<AtomicU64> = roots.iter().map(|_| AtomicU64::new(0)).collect();
    let mut queue = Queue {
        folders: VecDeque::new(),
        busy: 0,
    };
    for (i, root) in roots.iter().enumerate() {
        match std::fs::symlink_metadata(root) {
            Ok(m) if m.is_dir() => queue.folders.push_back((root.clone(), i)),
            Ok(m) => totals[i].store(m.len(), Ordering::Relaxed),
            Err(_) => {}
        }
    }
    let queue = Mutex::new(queue);
    let more = Condvar::new();
    let work = || {
        let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            // The newest first: a walk that goes deep keeps the queue short.
            let Some((dir, root)) = q.folders.pop_back() else {
                if q.busy == 0 {
                    more.notify_all();
                    return;
                }
                q = more.wait(q).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            q.busy += 1;
            drop(q);
            let mut inside = Vec::new();
            let mut bytes = 0;
            for e in list(&dir).unwrap_or_default() {
                if e.dir {
                    inside.push((dir.join(e.name), root));
                } else {
                    bytes += e.len;
                }
            }
            totals[root].fetch_add(bytes, Ordering::Relaxed);
            q = queue.lock().unwrap_or_else(|e| e.into_inner());
            q.busy -= 1;
            let found = inside.len();
            q.folders.extend(inside);
            if found > 1 || q.busy == 0 {
                more.notify_all();
            }
        }
    };
    if workers <= 1 {
        work();
    } else {
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    crate::sys::lower_disk_priority();
                    work();
                });
            }
        });
    }
    totals.into_iter().map(AtomicU64::into_inner).collect()
}

#[cfg(target_os = "macos")]
pub(crate) fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::OpenOptionsExt;

    const VDIR: u32 = 2;
    const VLNK: u32 = 5;
    // Not in `libc`: <sys/attr.h>.
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;
    let folder = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let mut wanted = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS
            | libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_ACCTIME
            | ATTR_CMN_ERROR,
        volattr: 0,
        dirattr: 0,
        fileattr: libc::ATTR_FILE_DATALENGTH,
        forkattr: 0,
    };
    let mut buf = vec![0u8; 64 * 1024];
    let mut out = Vec::new();
    loop {
        // SAFETY: an open folder, an attribute list and a buffer of the length given, all alive across the call.
        let n = unsafe {
            libc::getattrlistbulk(
                folder.as_raw_fd(),
                (&raw mut wanted).cast(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n == 0 {
            return Ok(out);
        }
        let mut rest = &buf[..];
        for _ in 0..n {
            let short = || io::Error::from(io::ErrorKind::InvalidData);
            let length = u32_at(rest, 0).ok_or_else(short)? as usize;
            let record = rest.get(..length).ok_or_else(short)?;
            rest = &rest[length..];
            // length, then the returned attribute set (common, volume, folder, file, fork).
            let common = u32_at(record, 4).ok_or_else(short)?;
            let file = u32_at(record, 16).ok_or_else(short)?;
            let mut at = 24;
            if common & ATTR_CMN_ERROR != 0 {
                if u32_at(record, at).ok_or_else(short)? != 0 {
                    continue;
                }
                at += 4;
            }
            if common & libc::ATTR_CMN_NAME == 0 {
                continue;
            }
            // A reference to the name: its offset from here, and its length with the NUL.
            let offset = u32_at(record, at).ok_or_else(short)? as usize;
            let len = u32_at(record, at + 4).ok_or_else(short)? as usize;
            let name = record
                .get(at + offset..at + offset + len.saturating_sub(1))
                .ok_or_else(short)?;
            at += 8;
            let mut kind = 0;
            if common & libc::ATTR_CMN_OBJTYPE != 0 {
                kind = u32_at(record, at).ok_or_else(short)?;
                at += 4;
            }
            // Each time is a `timespec`: seconds, then nanoseconds.
            let mut time = |bit| {
                if common & bit == 0 {
                    return None;
                }
                let secs = record.get(at..at + 8)?;
                at += 16;
                u64::try_from(i64::from_ne_bytes(secs.try_into().ok()?)).ok()
            };
            let modified = time(libc::ATTR_CMN_MODTIME);
            let accessed = time(libc::ATTR_CMN_ACCTIME);
            let len = if file & libc::ATTR_FILE_DATALENGTH != 0 {
                let bytes = record.get(at..at + 8).ok_or_else(short)?;
                u64::from_ne_bytes(bytes.try_into().map_err(|_| short())?)
            } else {
                0
            };
            out.push(Entry {
                name: std::ffi::OsString::from_vec(name.to_vec()),
                dir: kind == VDIR,
                link: kind == VLNK,
                len,
                modified,
                accessed,
            });
        }
    }
}

#[cfg(target_os = "macos")]
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    let secs = |t: io::Result<std::time::SystemTime>| {
        Some(
            t.ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs(),
        )
    };
    // Linux asks relative to the open folder; Windows lists with the sizes already there.
    Ok(std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some(Entry {
                name: e.file_name(),
                dir: m.is_dir(),
                link: m.file_type().is_symlink(),
                len: if m.is_dir() { 0 } else { m.len() },
                modified: secs(m.modified()),
                accessed: secs(m.accessed()),
            })
        })
        .collect())
}

#[cfg(test)]
#[path = "dirsize_tests.rs"]
mod tests;
