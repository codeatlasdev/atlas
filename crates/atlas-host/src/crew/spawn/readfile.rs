//! `Request::ReadFile`: read one file as a crewmate, for hostd.
//!
//! hostd (the crew user) can read every crewmate's sealed files, so a path a crewmate chose (the owner's `OPENCODE_CONFIG` file may
//! sit where the crewmate can write) must never be opened by hostd: a link to another crewmate's `opencode.json` would be followed and
//! its provider keys kept. Opened as the crewmate's own user, the same path reads only what the crewmate could already read. The
//! reader is `head` under `sh`, both from pinned directories, `test -f` first (a FIFO or a device, `/dev/zero`, is never opened), at
//! most [`READ_MAX`] + 1 bytes (`RLIMIT_FSIZE` as well), a deadline that ends the process group, and the bytes in an anonymous file.
//! A crewmate can make its own read slow (a file on a stalled mount, a path it keeps swapping): that costs its own turn the 10 s
//! deadline and nothing else, so it is accepted as a denial of service of itself, not of hostd or of another crewmate.
//! The helper adds no libc of its own for this: it is [`super::git`]'s process model with a different, fixed command.

use std::io::{self, Seek, SeekFrom};
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::exec::{Becoming, identity_for, spawn_becoming};
use super::git::scratch;
use super::protocol::{READ_MAX, ReadReq, Response};
use super::server::Config;
use super::validate::dir_in;

/// Seconds before the reader is killed. `test -f` leaves nothing that blocks; this is for a file on a stalled mount.
const DEADLINE: Duration = Duration::from_secs(10);
const DIRS: [&str; 2] = ["/usr/bin", "/bin"];

/// Run one request. The reply carries the file's bytes as an fd.
pub fn run(cfg: &Config, req: &ReadReq) -> (Response, Option<OwnedFd>) {
    match run_inner(cfg, req) {
        Ok((resp, fd)) => (resp, Some(fd)),
        Err(e) => (
            Response::Error {
                reason: format!("read: {e}"),
            },
            None,
        ),
    }
}

fn run_inner(cfg: &Config, req: &ReadReq) -> io::Result<(Response, OwnedFd)> {
    let ids = (cfg.resolve)(&req.user)?;
    let dir = dir_in(&cfg.cm_root, &req.user)
        .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))?;
    let identity = identity_for(ids)?;
    let sh = DIRS
        .iter()
        .map(|d| format!("{d}/sh"))
        .find(|p| std::path::Path::new(p).is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "sh is not installed"))?;
    let mut out = scratch()?;
    let mut cmd = Command::new(sh);
    cmd.arg0("sh")
        // The path is a positional parameter, never part of the script.
        .args([
            "-c",
            "test -f \"$1\" && exec head -c \"$2\" -- \"$1\"",
            "sh",
        ])
        .arg(&req.path)
        .arg((READ_MAX + 1).to_string())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", format!("{dir}/home"))
        .env("USER", &req.user)
        .env("LOGNAME", &req.user)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out.try_clone()?))
        .stderr(Stdio::null());
    #[cfg(target_os = "linux")]
    let leaf = cfg.memory.leaf(&req.user)?;
    #[cfg(target_os = "linux")]
    let procs = leaf.as_ref().map(|l| l.procs_fd());
    #[cfg(not(target_os = "linux"))]
    let procs = None;
    let mut child = spawn_becoming(
        &mut cmd,
        Becoming {
            identity,
            // `head` opens one file: it needs no network, so it stays out of the crewmate's namespace.
            netns: None,
            daemon: None,
            leaf: procs,
            tty: false,
            cwd: &dir,
            then: None,
            max_file: Some(READ_MAX + 1),
            #[cfg(target_os = "linux")]
            sandbox: None,
        },
    )?;
    drop(cmd);
    let deadline = Instant::now() + DEADLINE;
    let mut timed_out = false;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            atlas_core::sys::kill_tree(child.id());
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    atlas_core::sys::kill_tree(child.id());
    out.seek(SeekFrom::Start(0))?;
    Ok((
        Response::File {
            code: status.code(),
            timed_out,
        },
        OwnedFd::from(out),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::spawn::testing::{USER, rig};

    fn read(rig: &crate::crew::spawn::testing::Rig, path: &std::path::Path) -> io::Result<Vec<u8>> {
        rig.client.read_file(USER, &path.to_string_lossy())
    }

    // Every test here runs the real helper loop on a temp socket as the current user (`testing::Rig`); the identity switch itself
    // needs root: see the ignored test at the end.
    #[test]
    fn a_regular_file_is_read_and_a_missing_one_is_an_error() {
        let rig = rig();
        let f = rig.work().join("oc.json");
        std::fs::write(&f, r#"{"model":"a/b"}"#).unwrap();
        assert_eq!(read(&rig, &f).unwrap(), br#"{"model":"a/b"}"#);
        assert!(read(&rig, &rig.work().join("none.json")).is_err());
    }

    #[test]
    fn a_file_over_the_cap_is_refused_not_cut() {
        let rig = rig();
        let f = rig.work().join("big.json");
        std::fs::write(&f, vec![b' '; READ_MAX as usize]).unwrap();
        assert_eq!(read(&rig, &f).unwrap().len() as u64, READ_MAX);
        std::fs::write(&f, vec![b' '; READ_MAX as usize + 1]).unwrap();
        let e = read(&rig, &f).unwrap_err();
        assert!(e.to_string().contains("cap"), "{e}");
    }

    // A device that never ends and a pipe that nobody writes: neither is opened, neither stalls the helper or hostd.
    #[test]
    fn a_device_and_a_fifo_are_refused_at_once() {
        let rig = rig();
        let fifo = rig.work().join("pipe.json");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let start = Instant::now();
        assert!(read(&rig, std::path::Path::new("/dev/zero")).is_err());
        assert!(read(&rig, &fifo).is_err());
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "a special file stalled the read"
        );
    }

    #[test]
    fn a_path_that_is_not_absolute_or_names_another_user_is_refused_by_the_helper() {
        let rig = rig();
        let e = rig.client.read_file(USER, "oc.json").unwrap_err();
        assert!(e.to_string().contains("bad argv"), "{e}");
        let e = rig
            .client
            .read_file("atlas-cm-ffffffffffff", "/etc/hostname")
            .unwrap_err();
        assert!(!e.to_string().is_empty());
    }

    // Needs root on Linux: the real identity switch. Another crewmate's sealed config (mode 600, another uid) reached through a
    // link in this crewmate's tree is not readable as this crewmate, which is the point of reading as the crewmate; the file the
    // crewmate owns is read (CI's root job runs `crew::spawn --ignored`).
    #[test]
    #[ignore = "needs root on Linux: creates a system user and changes uid (see docs/contributing.md)"]
    fn a_link_to_another_users_private_file_is_not_read_as_the_crewmate() {
        use std::process::Command as C;
        assert_eq!(atlas_core::sys::euid(), 0, "this test must run as root");
        let user = "atlas-cm-fffffffffffd";
        let sh = |cmd: &str| C::new("sh").args(["-c", cmd]).status().unwrap().success();
        assert!(sh(&format!(
            "useradd --system --no-create-home --shell /usr/sbin/nologin {user}"
        )));
        struct Cleanup(&'static str);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = C::new("userdel").arg(self.0).status();
            }
        }
        let _guard = Cleanup("atlas-cm-fffffffffffd");
        let ids = super::super::exec::lookup(user).unwrap();
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("cm");
        let dir = root.join("fffffffffffd");
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let sealed = t.path().join("sealed.json");
        std::fs::write(&sealed, r#"{"providers":{"secret":{}}}"#).unwrap();
        let own = dir.join("home/oc.json");
        std::fs::write(&own, r#"{"model":"a/b"}"#).unwrap();
        std::os::unix::fs::symlink(&sealed, dir.join("home/link.json")).unwrap();
        assert!(sh(&format!(
            "chmod 755 {t} {r} {d} && chmod 600 {s} && chown -R {user}:{user} {d}/home && chmod 755 {d}/home",
            t = t.path().display(),
            r = root.display(),
            d = dir.display(),
            s = sealed.display(),
        )));
        let _ = ids;
        let cfg = Config {
            crew_uid: 0,
            cm_root: root.to_string_lossy().into_owned(),
            capture_dir: crate::crew::spawn::layout::CAPTURE_DIR.into(),
            rustup_home: crate::crew::spawn::layout::RUSTUP_HOME.into(),
            engines: vec![],
            resolve: super::super::exec::lookup,
            memory: std::sync::Arc::new(super::super::server::Memory::Off("test".into())),
            egress: || Ok(()),
            netns: |_| Ok(None),
            sessions_file: None,
        };
        let ask = |p: &std::path::Path| {
            run(
                &cfg,
                &ReadReq {
                    user: user.into(),
                    path: p.to_string_lossy().into_owned(),
                },
            )
        };
        let (resp, fd) = ask(&own);
        assert!(
            matches!(resp, Response::File { code: Some(0), .. }),
            "{resp:?}"
        );
        let mut got = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(fd.unwrap()), &mut got).unwrap();
        assert_eq!(got, r#"{"model":"a/b"}"#);
        let (resp, fd) = ask(&dir.join("home/link.json"));
        let mut got = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(fd.unwrap()), &mut got).unwrap();
        assert!(
            !matches!(resp, Response::File { code: Some(0), .. }) && got.is_empty(),
            "another user's private file was read through a link: {resp:?} {got:?}"
        );
    }
}
