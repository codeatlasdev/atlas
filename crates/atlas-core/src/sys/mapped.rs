//! A file appended to through a shared mapping, so that a `read` into it is on record the moment it returns: a
//! process killed right after the call that took the bytes from a pipe has lost none of them.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

/// The first size of the file (sparse: only what is written takes room).
const FIRST: usize = 1 << 20;

/// The file holds what was appended and then zeros: a reader takes it up to the first zero, so what is appended
/// holds none (text, such as JSON lines).
pub struct MappedAppend {
    file: File,
    map: *mut u8,
    size: usize,
    len: usize,
}

// SAFETY: the mapping is this value's alone, and reached only through `&mut self`.
unsafe impl Send for MappedAppend {}

fn map(file: &File, size: usize) -> io::Result<*mut u8> {
    file.set_len(size as u64)?;
    // SAFETY: a new mapping of `size` bytes of a file that long, at an address the kernel chooses.
    let map = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    if map == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    Ok(map.cast())
}

impl MappedAppend {
    /// `file` (open to read and write) holds `len` bytes; what follows them is written over.
    pub fn new(file: File, len: usize) -> io::Result<Self> {
        let size = (len + FIRST).next_power_of_two();
        // What a cut line left beyond `len` must not end up after what comes next.
        file.set_len(len as u64)?;
        let map = map(&file, size)?;
        Ok(Self {
            file,
            map,
            size,
            len,
        })
    }

    /// Where the next bytes go, at least `min` of them; [`MappedAppend::advance`] keeps what was put there.
    pub fn spare(&mut self, min: usize) -> io::Result<&mut [u8]> {
        if self.size - self.len < min {
            let size = (self.len + min).next_power_of_two();
            let next = map(&self.file, size)?;
            // SAFETY: the old mapping, of the old size, which nothing borrows any more.
            unsafe { libc::munmap(self.map.cast(), self.size) };
            (self.map, self.size) = (next, size);
        }
        // SAFETY: `len..size` is inside the mapping, borrowed as long as `self` is.
        Ok(unsafe { std::slice::from_raw_parts_mut(self.map.add(self.len), self.size - self.len) })
    }

    pub fn advance(&mut self, n: usize) {
        self.len = (self.len + n).min(self.size);
    }
}

impl Drop for MappedAppend {
    fn drop(&mut self) {
        // SAFETY: the mapping this value made.
        unsafe { libc::munmap(self.map.cast(), self.size) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_put_past_the_first_size_stays_in_the_file_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out");
        std::fs::write(&path, "kept\ncut").unwrap();
        let file = File::options().read(true).write(true).open(&path).unwrap();
        let mut out = MappedAppend::new(file, 5).unwrap();
        let big = vec![b'x'; FIRST * 2];
        out.spare(big.len()).unwrap()[..big.len()].copy_from_slice(&big);
        out.advance(big.len());
        drop(out);
        let held = std::fs::read(&path).unwrap();
        assert_eq!(&held[..5], b"kept\n");
        assert_eq!(held[5..5 + big.len()], big[..]);
        assert!(held[5 + big.len()..].iter().all(|b| *b == 0));
    }
}
