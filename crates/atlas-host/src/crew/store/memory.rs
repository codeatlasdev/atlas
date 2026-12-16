//! A crewmate's `memory.md` as files: its size, the whole text, and `memory.archive.md` (#1066).
//!
//! `memory.md` is the crewmate's own file: under isolation it lives in the crewmate's directory, the agent appends to
//! it, and hostd opens it without following a link (`spawn::layout`). The archive is hostd's: it lives in the crew store
//! beside `crewmate.json`, where the crewmate's own Linux user cannot read it, and no prompt names it.

use std::io;
use std::path::PathBuf;

use super::CrewStore;

/// The most of a memory file hostd reads whole to archive it. Past this it refuses rather than write back a cut.
pub(crate) const READ_MAX: u64 = 64 << 20;

impl CrewStore {
    /// `<crewmate_dir>/memory.archive.md`: what hostd moved out of `memory.md`. In hostd's own directory, never the
    /// crewmate's.
    pub fn memory_archive_path(&self, id: &str) -> PathBuf {
        self.crewmate_dir(id).join("memory.archive.md")
    }

    /// The size of `memory.md` in bytes, without reading it and without following a link (a link is no file of the
    /// crewmate's memory: 0).
    pub fn memory_len(&self, id: &str) -> u64 {
        // tree-access: metadata of the crewmate's memory file, a link is not followed
        std::fs::symlink_metadata(self.memory_path(id))
            .ok()
            .filter(|m| m.is_file())
            .map_or(0, |m| m.len())
    }

    /// The size of the archive in bytes; 0 when there is none.
    pub fn memory_archive_len(&self, id: &str) -> u64 {
        // tree-access: hostd's own file in the crew store
        std::fs::metadata(self.memory_archive_path(id)).map_or(0, |m| m.len())
    }

    /// The archive's text (at most `max` bytes of it); empty when there is none.
    pub fn read_memory_archive(&self, id: &str, max: u64) -> String {
        use std::io::Read;
        let mut bytes = Vec::new();
        // tree-access: hostd's own file in the crew store
        if let Ok(f) = std::fs::File::open(self.memory_archive_path(id)) {
            let _ = f.take(max).read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// `memory.md` whole, however large; an error for a file past [`READ_MAX`] or one that cannot be read (a missing file
    /// is the empty text).
    pub fn read_memory_whole(&self, id: &str) -> io::Result<String> {
        let path = self.memory_path(id);
        let read = if self.isolated(id).is_some() {
            // The crewmate owns the directory's content: never follow a link it planted there.
            super::super::spawn::layout::read_nofollow_max(&path, READ_MAX + 1)
        } else {
            // tree-access: the crew store's own crewmate directory (no isolation)
            std::fs::read_to_string(&path)
        };
        match read {
            Ok(t) if t.len() as u64 > READ_MAX => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "memory.md is larger than 64 MiB",
            )),
            Ok(t) => Ok(t),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e),
        }
    }

    /// Replace `memory.md` with exactly `text`, no cap applied: hostd's own rewrite after it moved the overflow out
    /// (`crew::memory`).
    pub(crate) fn write_memory_raw(&self, id: &str, text: &str) -> io::Result<()> {
        let path = self.memory_path(id);
        if self.isolated(id).is_some() {
            // Written in place: replacing the file would make hostd its owner, and the agent (the owner, writing
            // through the group bit) could no longer append to it. Never through a link the crewmate planted.
            return super::super::spawn::layout::write_nofollow(&path, text.as_bytes());
        }
        crate::paths::write_private(&path, text.as_bytes())
    }

    /// Append `text` to the archive and return its size before, so a failed move can put it back (`truncate_memory_archive`).
    pub(crate) fn append_memory_archive(&self, id: &str, text: &str) -> io::Result<u64> {
        use std::io::Write;
        let before = self.memory_archive_len(id);
        // tree-access: hostd's own file in the crew store; created 0600
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(self.memory_archive_path(id))?;
        f.write_all(text.as_bytes())?;
        f.sync_data()?;
        Ok(before)
    }

    /// Cut the archive back to `len` bytes: what [`append_memory_archive`](Self::append_memory_archive) added is taken
    /// out again.
    pub(crate) fn truncate_memory_archive(&self, id: &str, len: u64) {
        // tree-access: hostd's own file in the crew store
        if let Ok(f) = std::fs::OpenOptions::new()
            .write(true)
            .open(self.memory_archive_path(id))
        {
            let _ = f.set_len(len);
        }
    }
}
