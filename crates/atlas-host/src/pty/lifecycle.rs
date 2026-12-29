//! Sessions that outlive or predate this daemon: cold restore from scrollback,
//! adoption from a predecessor, and the freeze/thaw pair of a live handoff
//! (see [`crate::handoff`]).

#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use anyhow::{Context, Result};

#[cfg(unix)]
use super::master::{Master, Waiter};
use super::{Buf, Init, Meta, Session, bin_path, meta_path, ring_tail};
#[cfg(unix)]
use super::{Io, Isolation, open_append, saved};
#[cfg(unix)]
use crate::handoff::{ExitWatch, SessionState};
#[cfg(unix)]
use crate::keeper::{Entry, Keeper, Stdio};
use crate::protocol::Scope;

/// How long `freeze` waits (10 ms ticks) for a scrollback rewrite in flight.
#[cfg(unix)]
const REWRITE_WAIT_TICKS: u32 = 300;

/// Who owns a terminal: the keeper `pid` that holds it, else this daemon.
pub(super) fn owner(pid: Option<u32>) -> atlas_core::hygiene::Owner {
    pid.map(|pid| atlas_core::hygiene::Owner {
        pid,
        start: atlas_core::procs::start_time(pid).unwrap_or(0),
    })
    .unwrap_or_else(atlas_core::hygiene::Owner::current)
}

/// Record who owns every terminal of `sessions`: the keeper for those it holds (they outlive this daemon, so no
/// sweep may take them for orphans), this daemon for the rest.
pub(crate) fn own_all(dir: &Path, scroll_dir: &Path, sessions: &[Arc<Session>]) {
    #[cfg(unix)]
    let (keeper, held) = {
        let k = Keeper::at(dir);
        match (k.hello(), k.list()) {
            (Ok(h), Ok(list)) => (Some(h.pid), list.into_iter().map(|e| e.id).collect()),
            _ => (None, Vec::new()),
        }
    };
    #[cfg(windows)]
    let (keeper, held): (Option<u32>, Vec<String>) = {
        let _ = dir;
        (None, Vec::new())
    };
    let (kept, mine): (Vec<String>, Vec<String>) = sessions
        .iter()
        .map(|s| s.id.clone())
        .partition(|id| held.contains(id));
    let reg = atlas_core::hygiene::Registry::in_existing(&crate::paths::hygiene_base(scroll_dir));
    let _ = reg.set_owner(&kept, owner(keeper));
    let _ = reg.set_owner(&mine, atlas_core::hygiene::Owner::current());
}

/// Waits for the end of a program that is not this daemon's child: the keeper knows its code when it started it.
#[cfg(unix)]
pub(super) fn waiter(dir: &Path, id: &str, pid: Option<u32>) -> Waiter {
    let watch = pid.map(ExitWatch::new);
    let (k, id) = (Keeper::at(dir), id.to_string());
    Box::new(move || match k.wait(&id) {
        Ok(code) => code,
        Err(_) => watch.and_then(ExitWatch::wait),
    })
}

impl Session {
    /// Restore an exited session from a scrollback file left by a previous daemon.
    pub fn cold(id: &str, scroll_dir: &Path) -> Option<Arc<Session>> {
        let data = std::fs::read(bin_path(scroll_dir, id)).ok()?;
        let meta = std::fs::read(meta_path(scroll_dir, id))
            .ok()
            .and_then(|b| serde_json::from_slice::<Meta>(&b).ok())
            .map(|m| Meta {
                argv: Vec::new(),
                ..m
            })
            .unwrap_or(Meta {
                cwd: String::new(),
                argv: Vec::new(),
                scope: Scope::default(),
                created_at: 0,
                created_ms: 0,
            });
        let (ring, file_len) = ring_tail(&data);
        Some(Session::new(
            Init {
                id: id.to_string(),
                meta,
                pid: None,
                title: String::new(),
                exited: Some(None),
                size: (80, 24),
                io: None,
                buf: Buf::new(ring, None, file_len),
                #[cfg(unix)]
                iso: None,
            },
            scroll_dir,
        ))
    }

    /// Take over a session frozen by the previous daemon (see `handoff`). A live one
    /// arrives with its pty master `fd`; an exited one is restored like a cold session
    /// but keeps its title, size and exit code.
    #[cfg(unix)]
    pub fn adopt(
        st: SessionState,
        fd: Option<std::os::fd::OwnedFd>,
        scroll_dir: &Path,
        helper: Option<&crate::crew::spawn::client::Client>,
    ) -> Result<Arc<Session>> {
        let data = std::fs::read(bin_path(scroll_dir, &st.id)).unwrap_or_default();
        let (ring, file_len) = ring_tail(&data);
        // A terminal taken back from the keeper carries no title: the program's last one is in its output.
        let title = if st.title.is_empty() {
            super::title::TitleParser::default()
                .feed(&ring.iter().copied().collect::<Vec<u8>>())
                .map(super::title::shown)
                .unwrap_or_default()
        } else {
            st.title
        };
        let meta = Meta {
            cwd: st.cwd,
            argv: st.argv,
            scope: st.scope,
            created_at: st.created_at,
            created_ms: st.created_ms,
        };
        let mut buf = Buf::new(ring, None, file_len);
        // An isolated session keeps being driven through the helper after an upgrade. When the helper
        // is gone (isolation removed) the session cannot be signalled any more: it is adopted as a
        // plain one and ends with its pty.
        let iso = st
            .iso
            .clone()
            .zip(st.pid)
            .zip(helper)
            .map(|((r, pid), client)| Isolation {
                client: client.clone(),
                iso: r,
                pid,
            });
        let mut io = None;
        let mut run = None;
        if let (Some(fd), false) = (fd, st.exited) {
            let reader = fd
                .try_clone()
                // i18n-ignore: context of an error chain (the syscall that failed), read in logs
                .context("dup pty master")
                .map(std::fs::File::from)?;
            let writer = fd
                .try_clone()
                // i18n-ignore: context of an error chain (the syscall that failed), read in logs
                .context("dup pty master")
                .map(std::fs::File::from)?;
            buf.file = open_append(&bin_path(scroll_dir, &st.id));
            io = Some(Io {
                master: Some(Master::Fd(fd)),
                writer: Box::new(writer),
            });
            run = Some(reader);
        }
        let s = Session::new(
            Init {
                id: st.id,
                meta,
                pid: st.pid,
                title,
                exited: st.exited.then_some(st.exit_code),
                size: (st.cols, st.rows),
                io,
                buf,
                iso,
            },
            scroll_dir,
        );
        if let Some(reader) = run {
            // The child is not ours: no waitpid. Pty EOF, then the kqueue watch opened
            // now (while it is alive); the exit code is only known when the OS reports it.
            s.run(Box::new(reader), s.exit_waiter());
        }
        Ok(s)
    }

    /// Waiter for a child this daemon did not spawn (adopted, or resumed after a failed
    /// handoff). The watch is registered here, not when the waiter runs.
    #[cfg(unix)]
    fn exit_waiter(&self) -> Waiter {
        if let Some(iso) = &self.iso {
            return iso.waiter();
        }
        waiter(&crate::paths::hygiene_base(&self.dir), &self.id, self.pid)
    }

    /// Take back a terminal the keeper holds. `None`: it was closed meanwhile (its files are gone), and what
    /// still runs of it is ended.
    #[cfg(unix)]
    pub(crate) fn from_keeper(
        k: &Keeper,
        e: &Entry,
        scroll_dir: &Path,
        helper: Option<&crate::crew::spawn::client::Client>,
    ) -> Result<Option<Arc<Session>>> {
        let Some(saved) = saved(scroll_dir, &e.id) else {
            let _ = k.signal(&e.id, atlas_core::sys::SIGKILL);
            let _ = k.forget(&e.id, false);
            return Ok(None);
        };
        // With a master, the output still in it is read first and the end follows, as for a live one.
        let fd = match e.has_fd.then(|| k.take(&e.id)).transpose()? {
            Some(Stdio::Pty(fd)) => Some(fd),
            Some(Stdio::Pipes { .. }) => return Ok(None),
            None => None,
        };
        if fd.is_none() && e.exited.is_none() {
            return Ok(None);
        }
        let (cols, rows) = fd
            .as_ref()
            .and_then(|fd| atlas_core::sys::pty_size(fd.as_raw_fd()))
            .unwrap_or((80, 24));
        // A program that ended while nobody watched, and whose pid may be another's by now.
        let pid = Some(e.pid);
        // Ended and already read: shown as any terminal of an earlier daemon (no command), with its real code.
        let argv = if fd.is_some() {
            saved.meta.argv
        } else {
            Vec::new()
        };
        let state = SessionState {
            id: e.id.clone(),
            cwd: saved.meta.cwd,
            argv,
            scope: saved.meta.scope,
            created_at: saved.meta.created_at,
            created_ms: saved.meta.created_ms,
            title: String::new(),
            cols,
            rows,
            pid,
            file_len: 0,
            exited: fd.is_none(),
            exit_code: e.exited.flatten(),
            fd: None,
            iso: saved.iso,
        };
        let s = Session::adopt(state, fd, scroll_dir, helper)?;
        if s.title.lock().is_empty() {
            *s.title.lock() = saved.title;
        }
        if e.child
            && e.exited.is_none()
            && let Some(pid) = pid
        {
            // Recorded again: the hostd that started it may have died before it did.
            let root = atlas_core::hygiene::Root {
                session: e.id.clone(),
                owner: atlas_core::hygiene::Owner::current(),
                pid,
                start: atlas_core::procs::start_time(pid).unwrap_or(0),
                kind: atlas_core::hygiene::Kind::Terminal,
                label: s
                    .meta
                    .argv
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "shell".into()),
                project: Some(s.meta.cwd.clone()),
                started_at: s.meta.created_at,
            };
            let reg =
                atlas_core::hygiene::Registry::in_existing(&crate::paths::hygiene_base(scroll_dir));
            let _ = reg.add_root(root);
        }
        Ok(Some(s))
    }

    /// Give the keeper a copy of this live terminal's master (a no-op for a pipe or an ended one).
    #[cfg(unix)]
    pub(crate) fn park(&self, k: &Keeper) {
        if self.exited().is_some() {
            return;
        }
        let fd = self
            .io
            .lock()
            .as_ref()
            .and_then(|io| io.master.as_ref()?.dup_file().ok());
        if let (Some(fd), Some(pid)) = (fd, self.pid)
            && let Err(e) = k.park(&self.id, pid, &[fd.as_raw_fd()])
        {
            // i18n-ignore: log
            eprintln!("atlas hostd: keeper: could not hold {}: {e}", self.id);
        }
    }

    /// Whether `<id>.json` names a program that still runs.
    #[cfg(unix)]
    pub(crate) fn saved_runs(id: &str, scroll_dir: &Path) -> bool {
        saved(scroll_dir, id)
            .and_then(|s| s.pid)
            .is_some_and(atlas_core::sys::pid_alive)
    }

    /// Stop reading, flush what was read into the ring/file, and describe the session
    /// for the successor. Returns `None` for pipe-mode sessions (no pty master, so
    /// nothing to pass; they end with this daemon). The master fd stays owned by
    /// `self` until the caller has sent it.
    #[cfg(unix)]
    pub async fn freeze(&self) -> Option<(SessionState, Option<std::os::fd::RawFd>)> {
        let exited = self.exited();
        let fd = if exited.is_none() {
            let fd = self.io.lock().as_ref()?.master.as_ref()?.raw_fd()?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            *self.frozen.lock() = Some(tx);
            self.stop.set();
            // `set` wakes the reader at once; a session that exits while freezing finishes instead (then it is
            // reported as exited).
            let _ = tokio::time::timeout(Duration::from_secs(3), rx).await;
            Some(fd)
        } else {
            None
        };
        let exited = self.exited();
        let (cols, rows) = *self.size.lock();
        // The reader is stopped, so no new rewrite starts: wait (bounded) for the one in flight, else
        // the successor would read a file without the output it is still to receive, and a `.tmp-`.
        for _ in 0..REWRITE_WAIT_TICKS {
            if self.buf.lock().trim.is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let file_len = self.buf.lock().file_len;
        Some((
            SessionState {
                id: self.id.clone(),
                cwd: self.meta.cwd.clone(),
                argv: self.meta.argv.clone(),
                scope: self.meta.scope.clone(),
                created_at: self.meta.created_at,
                created_ms: self.meta.created_ms,
                title: self.title.lock().clone(),
                cols,
                rows,
                pid: self.pid,
                file_len,
                exited: exited.is_some(),
                exit_code: exited.flatten(),
                fd: None,
                iso: self.iso.as_ref().map(|i| i.iso.clone()),
            },
            if exited.is_none() { fd } else { None },
        ))
    }

    /// Resume reading after a failed handoff (the successor never took the session).
    #[cfg(unix)]
    pub fn thaw(self: &Arc<Self>) {
        if self.exited().is_some() {
            return;
        }
        self.stop.clear();
        let reader = self
            .io
            .lock()
            .as_ref()
            .and_then(|io| io.master.as_ref()?.dup_file().ok());
        if let Some(reader) = reader {
            self.run(Box::new(reader), self.exit_waiter());
        }
    }
}
