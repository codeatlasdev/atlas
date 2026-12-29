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
use super::{Io, Isolation, Saved, open_append, saved};
#[cfg(unix)]
use crate::handoff::{ExitWatch, SessionState};
#[cfg(unix)]
use crate::keeper::{Entry, Keeper, Stdio};
use crate::protocol::Scope;

/// Who owns a terminal: the keeper `pid` that holds it, else this daemon.
pub(super) fn owner(pid: Option<u32>) -> atlas_core::hygiene::Owner {
    pid.map(|pid| atlas_core::hygiene::Owner {
        pid,
        start: atlas_core::procs::start_time(pid).unwrap_or(0),
    })
    .unwrap_or_else(atlas_core::hygiene::Owner::current)
}

/// Record who holds every live terminal of `sessions`, in one write: the keeper those it lists (they outlive this
/// daemon), this daemon the rest. A terminal whose record was never written (hostd died first, a full disk) gets
/// one. A keeper that does not answer leaves the records as they are. `false`: they are not written yet.
pub(crate) fn own_all(dir: &Path, scroll_dir: &Path, sessions: &[Arc<Session>]) -> bool {
    #[cfg(unix)]
    let (keeper, held) = {
        let k = Keeper::at(dir);
        match (k.hello(), k.list()) {
            (Ok(h), Ok(list)) => (Some(h.pid), list.into_iter().map(|e| e.id).collect()),
            _ if crate::keeper::pid(dir).is_some() => return false,
            _ => (None, Vec::new()),
        }
    };
    #[cfg(windows)]
    let (keeper, held): (Option<u32>, Vec<String>) = {
        let _ = dir;
        (None, Vec::new())
    };
    let (kept, mine) = (owner(keeper), atlas_core::hygiene::Owner::current());
    let roots = sessions
        .iter()
        .filter(|s| s.exited().is_none() && !s.isolated())
        .filter_map(|s| {
            let by_keeper = held.contains(&s.id);
            s.root(if by_keeper { kept } else { mine })
        })
        .collect();
    let reg = atlas_core::hygiene::Registry::in_existing(&crate::paths::hygiene_base(scroll_dir));
    let written = reg.add_roots(roots);
    if let Err(e) = &written {
        // i18n-ignore: log
        log_line!("atlas hostd: could not record who holds the terminals: {e}");
    }
    written.is_ok()
}

/// Waits for the end of a program that is not this daemon's child: the keeper knows its code when it started it.
#[cfg(unix)]
pub(super) fn waiter(dir: &Path, id: &str, pid: Option<u32>) -> Waiter {
    let watch = pid.map(ExitWatch::new);
    let (k, id) = (Keeper::at(dir), id.to_string());
    Box::new(move || match k.wait_end(&id) {
        Ok((code, signal)) => {
            if let (Some(pid), Some(signal)) = (pid, signal) {
                crate::close::note_signal(pid, &atlas_core::sys::signal_name(signal));
            }
            code
        }
        Err(_) => watch.and_then(ExitWatch::wait),
    })
}

impl Session {
    /// Restore an exited session from a scrollback file left by a previous daemon.
    pub fn cold(id: &str, scroll_dir: &Path) -> Option<Arc<Session>> {
        let lost = Session::lost(scroll_dir, id)?;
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
        let mut meta = meta;
        let (mut size, mut title, mut track) = ((80, 24), String::new(), None);
        // Lost while running: the folder, size and title it had then, not those it started with.
        if let Some(l) = lost {
            (size, title, meta.cwd, track) = (l.size, l.title, l.cwd, Some(l.track));
        }
        let s = Session::new(
            Init {
                id: id.to_string(),
                meta,
                pid: None,
                title,
                exited: Some(None),
                size,
                io: None,
                buf: Buf::new(ring, None, file_len),
                #[cfg(unix)]
                iso: None,
            },
            scroll_dir,
        );
        if let Some(t) = track {
            *s.track.lock() = t;
        }
        Some(s)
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
        // It left while the previous hostd watched it: that is not the host going away.
        if st.exited {
            *s.ended.lock() = Some(crate::close::Ended::Exit);
        }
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

    /// Take back a terminal the keeper holds. `None`: it has ended and nothing of it is left to show. A live program
    /// is taken whatever its files say: missing (a full disk, an older build's close) or unreadable, it is shown
    /// with what is known of it.
    #[cfg(unix)]
    pub(crate) fn from_keeper(
        k: &Keeper,
        e: &Entry,
        scroll_dir: &Path,
        helper: Option<&crate::crew::spawn::client::Client>,
    ) -> Result<Option<Arc<Session>>> {
        // Closed by someone: its program ended and its files were removed.
        if e.exited.is_some()
            && !meta_path(scroll_dir, &e.id).exists()
            && !bin_path(scroll_dir, &e.id).exists()
        {
            let _ = k.forget(&e.id, false);
            return Ok(None);
        }
        let saved = saved(scroll_dir, &e.id).unwrap_or_else(Saved::unknown);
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
        // It ended while nobody watched: whatever has its pid now is not it.
        if e.exited.is_some() {
            s.born.store(0, std::sync::atomic::Ordering::Relaxed);
        }
        if s.title.lock().is_empty() {
            *s.title.lock() = saved.title;
        }
        Ok(Some(s))
    }

    /// Give the keeper a copy of this live terminal's master and record it as the holder. `false`: nothing was
    /// parked (a pipe, an ended one, a keeper that did not take it); the watcher tries again.
    #[cfg(unix)]
    pub(crate) fn park(&self, k: &Keeper) -> bool {
        if self.exited().is_some() {
            return false;
        }
        let fd = self
            .io
            .lock()
            .as_ref()
            .and_then(|io| io.master.as_ref()?.dup_file().ok());
        let (Some(fd), Some(pid)) = (fd, self.pid) else {
            return false;
        };
        match k.park(&self.id, pid, &[fd.as_raw_fd()]) {
            Ok(()) => true,
            Err(e) => {
                // i18n-ignore: log
                log_line!("atlas hostd: keeper: could not hold {}: {e}", self.id);
                false
            }
        }
    }

    /// Whether `<id>.json` names a program that is known to have ended.
    #[cfg(unix)]
    pub(crate) fn saved_ended(id: &str, scroll_dir: &Path) -> bool {
        saved(scroll_dir, id)
            .and_then(|s| s.pid)
            .is_some_and(|pid| !atlas_core::sys::pid_alive(pid))
    }

    fn isolated(&self) -> bool {
        #[cfg(unix)]
        {
            self.iso.is_some()
        }
        #[cfg(windows)]
        {
            false
        }
    }

    /// This terminal's registry record, under `owner`.
    fn root(&self, owner: atlas_core::hygiene::Owner) -> Option<atlas_core::hygiene::Root> {
        let pid = self.pid?;
        let start = atlas_core::procs::start_time(pid)?;
        // The program ended and its number is another process's by now: a record would end that one.
        #[cfg(unix)]
        if start != self.born.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        Some(atlas_core::hygiene::Root {
            session: self.id.clone(),
            owner,
            pid,
            start,
            kind: atlas_core::hygiene::Kind::Terminal,
            label: self
                .meta
                .argv
                .first()
                .cloned()
                .unwrap_or_else(|| "shell".into()),
            project: Some(self.meta.cwd.clone()),
            started_at: self.meta.created_at,
        })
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
        // The reader is stopped, so no new rewrite starts.
        self.rewritten().await;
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
