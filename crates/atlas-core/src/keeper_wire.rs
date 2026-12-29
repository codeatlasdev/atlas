//! The little every sweeper needs to know of hostd's terminal keeper (`atlas_host::keeper`): which sessions it holds.
//! A terminal the keeper lists is running work, whatever a registry record says of its owner.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The protocol every keeper speaks: frames of `u32` length, `u16` protocol, `u8` operation, payload.
pub const PROTO: u16 = 1;
pub const LIST: u8 = 4;

pub fn socket(dir: &Path) -> PathBuf {
    dir.join("keeper.sock")
}

/// Locked while a keeper runs for `dir`; holds its pid.
pub fn lock_file(dir: &Path) -> PathBuf {
    dir.join("keeper.lock")
}

/// The pid in the keeper's lock file, when that process runs.
pub fn pid(dir: &Path) -> Option<u32> {
    let pid = std::fs::read_to_string(lock_file(dir))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    crate::sys::pid_alive(pid).then_some(pid)
}

pub enum Held {
    Nobody,
    Sessions(Vec<String>),
    /// A keeper runs and does not answer: it may hold anything.
    Silent,
}

pub fn held(dir: &Path) -> Held {
    match list(dir) {
        Some(ids) => Held::Sessions(ids),
        None if pid(dir).is_some() => Held::Silent,
        None => Held::Nobody,
    }
}

fn list(dir: &Path) -> Option<Vec<String>> {
    let mut s = UnixStream::connect(socket(dir)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    let [a, b] = PROTO.to_le_bytes();
    s.write_all(&[3, 0, 0, 0, a, b, LIST]).ok()?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).ok()?;
    let len = u32::from_le_bytes(head) as usize;
    if !(7..=4 << 20).contains(&len) {
        return None;
    }
    let mut reply = vec![0u8; len];
    s.read_exact(&mut reply).ok()?;
    // protocol, status (0: ok), count.
    let (status, mut rest) = (reply[2], &reply[3..]);
    let mut take = |n: usize| {
        let (head, tail) = rest.split_at_checked(n)?;
        rest = tail;
        Some(head)
    };
    let word = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let count = word(take(4)?);
    let mut ids = Vec::new();
    for _ in 0..count {
        let n = word(take(4)?);
        ids.push(String::from_utf8(take(n)?.to_vec()).ok()?);
        // pid, child, exited, code, held, pipes.
        take(4 + 1 + 1 + 4 + 1 + 1)?;
    }
    (status == 0).then_some(ids)
}
