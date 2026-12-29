//! Permissions, identity and the advisory lock of one file.

use super::*;

/// Identity of the file behind an open handle (device + inode on Unix, volume serial + file index
/// on Windows): two handles name the same file exactly when their identities are equal, even
/// after a rename. `None` when the OS will not say.
pub fn file_identity(f: &File) -> Option<(u64, u64)> {
    imp::file_identity(f)
}

/// Files created through `o` are readable by this user only: mode 0600 on Unix. On Windows a new
/// file takes its folder's ACL, and `~/.atlas` lies in the user's private profile.
pub fn owner_only(o: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(o, 0o600);
    o
}

/// `o` fails on a symbolic link in the file's own place instead of following it (Unix).
pub fn no_follow(o: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(o, libc::O_NOFOLLOW);
    o
}

/// Opening through `o` never waits: a named pipe nobody writes to opens at once instead of blocking (Unix). The caller
/// still asks the handle what it opened.
pub fn non_blocking(o: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(o, libc::O_NONBLOCK);
    o
}

/// Give `file` exactly these permission bits (Unix; a no-op elsewhere), whatever the umask was when it was
/// created: the umask narrows the mode a file is created with, and a file that other users must open (a lock
/// on a crew server) cannot take that.
pub fn set_file_mode(file: &File, bits: u32) -> io::Result<()> {
    #[cfg(unix)]
    return file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(bits));
    #[cfg(not(unix))]
    {
        let _ = (file, bits);
        Ok(())
    }
}

/// Is `path` a directory with the sticky bit (Unix: `/tmp`'s `1777`): a place every user may create files in and
/// nobody may remove or rename another user's. Always `false` elsewhere.
pub fn is_sticky_dir(path: &Path) -> bool {
    #[cfg(unix)]
    return std::fs::metadata(path).is_ok_and(|m| {
        m.is_dir() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o1000 != 0
    });
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Take an exclusive, non-blocking advisory lock on `file`, held until the file is closed.
/// `Ok(false)` when another process holds it. On Windows the lock covers a byte far past the end
/// of the file, so the file's own contents (a pid) stay readable by the processes that lost.
pub fn try_lock(file: &File) -> io::Result<bool> {
    imp::try_lock(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_lock_on_the_same_file_fails_and_the_contents_stay_readable() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.lock");
        std::fs::write(&p, "1234").unwrap();
        let a = File::options().read(true).write(true).open(&p).unwrap();
        let b = File::options().read(true).write(true).open(&p).unwrap();
        assert!(try_lock(&a).unwrap());
        assert!(!try_lock(&b).unwrap());
        // The loser reads the holder's pid (Windows byte-range locks are mandatory).
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "1234");
        drop(a);
        // A sibling test that forks between `open` and `exec` holds the open file description for
        // that instant, so the release is bounded, not instant (the lock is per description).
        let end = std::time::Instant::now() + crate::scaling::HANG;
        while !try_lock(&b).unwrap() {
            assert!(
                std::time::Instant::now() < end,
                "the lock was never released"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn file_identity_follows_the_file_across_a_rename_and_tells_files_apart() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.log"), d.path().join("b.log"));
        std::fs::write(&a, "1").unwrap();
        std::fs::write(&b, "2").unwrap();
        let held = File::open(&a).unwrap();
        let id = file_identity(&held).unwrap();
        assert_ne!(Some(id), file_identity(&File::open(&b).unwrap()));
        let moved = d.path().join("a.prev.log");
        std::fs::rename(&a, &moved).unwrap();
        assert_eq!(Some(id), file_identity(&File::open(&moved).unwrap()));
        // A new file at the old name is a different file.
        std::fs::write(&a, "3").unwrap();
        assert_ne!(Some(id), file_identity(&File::open(&a).unwrap()));
    }
}
