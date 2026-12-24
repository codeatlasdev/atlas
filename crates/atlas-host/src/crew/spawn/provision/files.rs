//! Creating and repairing directories and files as root without following what a crewmate planted.

use super::*;

/// What an entry of a crewmate's directory must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Dir,
    File,
}

/// Create `path` if it is missing, then [`apply`] owner and mode to it.
pub(super) fn ensure(path: &Path, kind: Kind, mode: u32, ids: &(u32, u32)) -> io::Result<()> {
    let (parent, name) = split(path)?;
    let parent = open_dir(parent)?;
    // SAFETY: valid fd and NUL-terminated name; 0700/0600 until `apply` sets the real mode.
    let made = unsafe {
        match kind {
            Kind::Dir => libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700),
            Kind::File => {
                let fd = libc::openat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_WRONLY
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600,
                );
                if fd >= 0 {
                    libc::close(fd);
                    0
                } else {
                    -1
                }
            }
        }
    };
    if made != 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
        return Err(io::Error::last_os_error());
    }
    apply_at(&parent, &name, path, kind, mode, ids)
}

/// Give `path` this owner and mode, **without following a link**. The crewmate controls what is in
/// its directory (and, before [`Who::Root`], the directory itself), and this runs as root: a plain
/// `chown(path)` or `chmod(path)` on `memory.md -> /etc/passwd` would change `/etc/passwd`. The entry
/// is opened relative to its parent with `O_NOFOLLOW`, its type is checked on the open fd, and
/// `fchown`/`fchmod` act on that fd, so nothing can be swapped between the check and the change.
fn apply_at(
    parent: &OwnedFd,
    name: &std::ffi::CStr,
    path: &Path,
    kind: Kind,
    mode: u32,
    (uid, gid): &(u32, u32),
) -> io::Result<()> {
    // `O_NONBLOCK`: a FIFO planted here must not hang the (serial) service on open.
    // SAFETY: valid fd and NUL-terminated name.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let e = io::Error::last_os_error();
        return Err(if e.raw_os_error() == Some(libc::ELOOP) {
            refuse(path, "is a symbolic link")
        } else {
            e
        });
    }
    // SAFETY: openat returned a fresh fd we own.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: zeroed stat is a valid out-parameter.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: valid fd and out-pointer.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (want, label) = match kind {
        Kind::Dir => (libc::S_IFDIR, "is not a directory"),
        Kind::File => (libc::S_IFREG, "is not a regular file"),
    };
    if st.st_mode & libc::S_IFMT != want {
        return Err(refuse(path, label));
    }
    // A second name for a file is a way to reach something else with the same change.
    if kind == Kind::File && st.st_nlink > 1 {
        return Err(refuse(path, "has more than one hard link"));
    }
    // `chown` first: it clears the setuid and setgid bits that the `chmod` after it sets.
    // SAFETY: valid fd.
    if unsafe { libc::fchown(fd.as_raw_fd(), *uid, *gid) } != 0
        || unsafe { libc::fchmod(fd.as_raw_fd(), mode as libc::mode_t) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn refuse(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{} {why}: refusing to change it", path.display()),
    )
}

fn split(path: &Path) -> io::Result<(&Path, std::ffi::CString)> {
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, "not a path of an entry");
    let name = path.file_name().ok_or_else(bad)?;
    let name = std::ffi::CString::new(name.as_encoded_bytes()).map_err(|_| bad())?;
    Ok((path.parent().ok_or_else(bad)?, name))
}

/// A directory by path, never through a link at its last component.
fn open_dir(path: &Path) -> io::Result<OwnedFd> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))?;
    // SAFETY: valid NUL-terminated path.
    let fd = unsafe {
        libc::open(
            c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: open returned a fresh fd we own.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// `atlas-cm-<12 hex>` account names in the text of a passwd file, sorted.
pub fn crewmate_users_in(passwd: &str) -> Vec<String> {
    let mut v: Vec<String> = passwd
        .lines()
        .filter_map(|l| l.split(':').next())
        .filter(|n| slug_of(n).is_ok())
        .map(str::to_string)
        .collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    // ---- per-crewmate egress (#693) ---------------------------------------------------------------

    use super::egress::tests::FakeResolver;

    // ---- a crewmate that owns its directory must not steer root's chown/chmod --------------------

    fn my_ids() -> (u32, u32) {
        (atlas_core::sys::euid(), atlas_core::sys::egid())
    }

    fn mode_of(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o7777
    }

    // Regression (security review of #448, B1): the provisioning service runs as root with CAP_CHOWN and
    // CAP_FOWNER on every task, and the crewmate owned `<dir>`, so it could `ln -s /etc/passwd memory.md`
    // and have root chown/chmod the target. A link at any entry is refused and its target is untouched.
    #[test]
    fn apply_refuses_a_symlink_planted_at_an_entry_and_leaves_its_target_alone() {
        let t = tempfile::tempdir().unwrap();
        let secret_file = t.path().join("secret");
        std::fs::write(&secret_file, b"x").unwrap();
        std::fs::set_permissions(&secret_file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let secret_dir = t.path().join("secretdir");
        std::fs::create_dir(&secret_dir).unwrap();
        std::fs::set_permissions(&secret_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        for (name, kind, target, mode, before) in [
            ("memory.md", Kind::File, &secret_file, 0o660, 0o600),
            ("work", Kind::Dir, &secret_dir, 0o2770, 0o700),
            ("tasks", Kind::Dir, &secret_dir, 0o2770, 0o700),
            ("home", Kind::Dir, &secret_dir, 0o700, 0o700),
            ("crew-runtime", Kind::Dir, &secret_dir, 0o750, 0o700),
        ] {
            let link = t.path().join(name);
            std::os::unix::fs::symlink(target, &link).unwrap();
            let e = ensure(&link, kind, mode, &my_ids()).unwrap_err();
            assert!(e.to_string().contains("symbolic link"), "{name}: {e}");
            assert_eq!(mode_of(target), before, "{name}: the target's mode changed");
        }
        // A dangling link is no better: creating the file must not write through it.
        let gone = t.path().join("gone");
        let dangling = t.path().join("dangling");
        std::os::unix::fs::symlink(&gone, &dangling).unwrap();
        assert!(ensure(&dangling, Kind::File, 0o660, &my_ids()).is_err());
        assert!(!gone.exists(), "created the link's target");
    }

    // The directory itself may be the link (a crewmate of an install made before `<dir>` was root's).
    #[test]
    fn ensure_refuses_when_the_parent_of_an_entry_is_a_link() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = t.path().join("dir");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(ensure(&link.join("work"), Kind::Dir, 0o2770, &my_ids()).is_err());
        assert!(!real.join("work").exists());
    }

    #[test]
    fn ensure_refuses_the_wrong_type_and_a_hard_linked_file_and_never_blocks_on_a_fifo() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("memory.md");
        std::fs::write(&file, b"x").unwrap();
        let e = ensure(&file, Kind::Dir, 0o700, &my_ids()).unwrap_err();
        assert!(e.to_string().contains("not a directory"), "{e}");
        let dir = t.path().join("work");
        std::fs::create_dir(&dir).unwrap();
        let e = ensure(&dir, Kind::File, 0o660, &my_ids()).unwrap_err();
        assert!(e.to_string().contains("not a regular file"), "{e}");
        let other = t.path().join("other-name");
        std::fs::hard_link(&file, &other).unwrap();
        let e = ensure(&file, Kind::File, 0o660, &my_ids()).unwrap_err();
        assert!(e.to_string().contains("hard link"), "{e}");
        let fifo = t.path().join("fifo");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: valid path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(ensure(&fifo, Kind::File, 0o660, &my_ids()).is_err());
    }

    #[test]
    fn ensure_creates_what_is_missing_with_the_asked_mode_and_repairs_what_is_there() {
        let t = tempfile::tempdir().unwrap();
        let (d, f) = (t.path().join("work"), t.path().join("memory.md"));
        ensure(&d, Kind::Dir, 0o2770, &my_ids()).unwrap();
        ensure(&f, Kind::File, 0o660, &my_ids()).unwrap();
        assert_eq!((mode_of(&d), mode_of(&f)), (0o2770, 0o660));
        std::fs::write(&f, b"kept").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        ensure(&f, Kind::File, 0o660, &my_ids()).unwrap();
        assert_eq!(mode_of(&f), 0o660);
        assert_eq!(
            std::fs::read(&f).unwrap(),
            b"kept",
            "contents are never touched"
        );
        // The parent is never created: a missing root of the crewmates is an install problem.
        assert!(ensure(&t.path().join("no/such/dir"), Kind::Dir, 0o700, &my_ids()).is_err());
    }

    // ---- real filesystem: modes survive chown (setgid is dropped by a chown after chmod) -------

    #[test]
    fn ensure_sets_the_setgid_bit_that_a_later_chown_would_have_cleared() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("work");
        std::fs::create_dir(&d).unwrap();
        ensure(&d, Kind::Dir, 0o2770, &my_ids()).unwrap();
        let mode = std::fs::metadata(&d).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o2770, "{mode:o}");
    }
}
