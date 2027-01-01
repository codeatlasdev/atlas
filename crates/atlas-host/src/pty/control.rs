//! Driving and inspecting a live session: input, resize, signals, kill,
//! scrollback maintenance, text/summary/cwd queries.

use std::time::Duration;

use anyhow::{Result, anyhow};
use portable_pty::PtySize;
use serde_json::{Value, json};

use super::{Session, bin_path, meta_path, open_append};

impl Session {
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        *self.size.lock() = (cols, rows);
        self.touch();
        if let Some(master) = self.io.lock().as_ref().and_then(|io| io.master.as_ref()) {
            master.resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })?;
        }
        Ok(())
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        *self.size.lock()
    }

    pub(crate) fn title(&self) -> String {
        self.title.lock().clone()
    }

    /// Bytes this terminal has in its scrollback file: a change says it printed.
    pub(crate) fn output_len(&self) -> u64 {
        self.buf.lock().file_len
    }

    /// Signal the child (session leader). Exact PID only, never a group.
    #[cfg(unix)]
    pub fn signal(&self, sig: &str) -> Result<()> {
        let s = match sig {
            "TERM" => atlas_core::sys::SIGTERM,
            "KILL" => atlas_core::sys::SIGKILL,
            "INT" => libc::SIGINT,
            "HUP" => atlas_core::sys::SIGHUP,
            // i18n-ignore: the text of a failed `pty_signal` reply: clients ignore it or show it as the cause, nothing parses it
            other => return Err(anyhow!("unknown signal {other}")),
        };
        if self.exited().is_some() {
            return Ok(());
        }
        // Another user's process: only the helper may signal it.
        if let Some(iso) = &self.iso {
            return Ok(iso.signal(s)?);
        }
        // i18n-ignore: the text of a failed `pty_signal` reply: clients ignore it or show it as the cause, nothing parses it
        let pid = self.pid.ok_or_else(|| anyhow!("no pid"))?;
        // Only while the pid is still this terminal's program (the keeper reaps it the moment it ends, so the number
        // may be another's). Asked of the system, not of the keeper: a hung one must not stall the connection.
        // macOS does not tell the start of a setuid program (`top`): that one is still this terminal's.
        let born = self.born.load(std::sync::atomic::Ordering::Relaxed);
        if atlas_core::procs::start_time(pid).is_none_or(|s| s == born) {
            atlas_core::sys::signal_pid(pid, s);
        }
        Ok(())
    }

    /// Windows has no signals: `INT` types Ctrl-C into the console (ConPTY turns it into a
    /// `CTRL_C_EVENT` for the foreground program); `TERM`, `KILL` and `HUP` end the shell and
    /// everything it started.
    #[cfg(windows)]
    pub fn signal(&self, sig: &str) -> Result<()> {
        if !matches!(sig, "TERM" | "KILL" | "INT" | "HUP") {
            // i18n-ignore: the text of a failed `pty_signal` reply: clients ignore it or show it as the cause, nothing parses it
            return Err(anyhow!("unknown signal {sig}"));
        }
        if self.exited().is_some() {
            return Ok(());
        }
        if sig == "INT" {
            return self.write(b"\x03");
        }
        // i18n-ignore: the text of a failed `pty_signal` reply: clients ignore it or show it as the cause, nothing parses it
        let pid = self.pid.ok_or_else(|| anyhow!("no pid"))?;
        atlas_core::sys::kill_tree(pid);
        Ok(())
    }

    /// Poll up to `ticks` × 100 ms for the child to exit.
    async fn wait_exit(&self, ticks: u32) {
        for _ in 0..ticks {
            if self.exited().is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// TERM, wait up to 3 s, then KILL; then everything still carrying the session's tag. The
    /// shell alone is signalled above (a group or negative pid could hit a recycled one), so a
    /// dev server or a browser it started, even one that daemonized, outlives it until this.
    pub async fn kill(&self) {
        if self.signal("TERM").is_ok() {
            self.wait_exit(30).await;
            if self.exited().is_none() {
                let _ = self.signal("KILL");
                self.wait_exit(10).await;
            }
        }
        self.reap_tagged().await;
        // A writer still waiting on the program lets go now that nothing holds the terminal open.
        self.input.close();
    }

    /// [`reap_tagged`](Self::reap_tagged) from a synchronous, non-async context (the session
    /// ended by itself): a detached blocking thread, never the caller's.
    pub(super) fn reap_leftovers(&self) {
        #[cfg(unix)]
        if let Some(iso) = self.iso.clone() {
            std::thread::spawn(move || {
                let _ = iso.reap();
            });
            return;
        }
        let (id, dir) = (self.id.clone(), self.dir.clone());
        std::thread::spawn(move || reap_session_tree(&dir, &id));
    }

    /// End every process tagged with this session, off the runtime.
    async fn reap_tagged(&self) {
        #[cfg(unix)]
        if let Some(iso) = self.iso.clone() {
            let _ = tokio::task::spawn_blocking(move || iso.reap()).await;
            return;
        }
        let (id, dir) = (self.id.clone(), self.dir.clone());
        let _ = tokio::task::spawn_blocking(move || reap_session_tree(&dir, &id)).await;
    }

    /// Where the files sent to this terminal are kept (`pane_file_put`), as long as its record.
    pub(crate) fn files_dir(&self) -> std::path::PathBuf {
        self.dir.join(format!("{}.files", self.id))
    }

    pub fn remove_files(&self) {
        // Under the buffer lock, so a scrollback rewrite in flight sees `gone` and does not bring
        // the file back (a terminal nobody closed, to the next hostd start).
        let mut b = self.buf.lock();
        b.gone = true;
        b.trim = None;
        b.file = None;
        let _ = std::fs::remove_file(bin_path(&self.dir, &self.id));
        let _ = std::fs::remove_file(meta_path(&self.dir, &self.id));
        let _ = std::fs::remove_file(super::batch_path(&self.dir, &self.id));
        super::back::remove(&self.dir, &self.id);
        let _ = std::fs::remove_dir_all(self.files_dir());
        drop(b);
        self.input.forget();
        self.unhold(false);
    }

    /// Tell the keeper to let go of the terminal; `keep_status`: the program ended and its code stays.
    pub(crate) fn unhold(&self, keep_status: bool) {
        #[cfg(unix)]
        {
            let base = crate::paths::hygiene_base(&self.dir);
            if crate::keeper::socket(&base).exists() {
                let _ = crate::keeper::Keeper::at(&base).forget(&self.id, keep_status);
            }
        }
        #[cfg(windows)]
        let _ = keep_status;
    }

    pub fn clear(&self) {
        let mut b = self.buf.lock();
        b.ring.clear();
        b.file_len = 0;
        b.epoch += 1;
        if let Some(t) = b.trim.as_mut() {
            t.clear();
        }
        if b.gone {
            return;
        }
        let p = bin_path(&self.dir, &self.id);
        let _ = std::fs::write(&p, b"");
        if b.file.is_some() {
            b.file = open_append(&p);
        }
    }

    /// Last `lines` lines of the ring, ANSI removed.
    pub fn read_text(&self, lines: u32) -> String {
        let raw = self.buf.lock().ring_bytes();
        let text = crate::strip_ansi(&String::from_utf8_lossy(&raw));
        let all: Vec<&str> = text.trim_end_matches('\n').lines().collect();
        let from = all.len().saturating_sub(lines as usize);
        all[from..].join("\n")
    }

    /// The program in the foreground: the newest process under the shell, or the shell itself
    /// (Windows has no terminal process groups).
    #[cfg(windows)]
    pub(crate) fn foreground(&self) -> Option<(i32, String)> {
        let pid = self.pid?;
        if self.exited().is_some() {
            return None;
        }
        let rows = atlas_core::sys::process_rows();
        let fg = atlas_core::sys::descendants(pid, &rows)
            .last()
            .copied()
            .unwrap_or(pid);
        let name = rows.iter().find(|r| r.pid == fg)?.exe.clone();
        let name = name
            .strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".EXE"))
            .unwrap_or(&name)
            .to_string();
        Some((fg as i32, name))
    }

    /// The terminal sits at its own shell's prompt: no program is in front of it. On Windows, which has no
    /// foreground group, a shell with nothing running under it.
    pub(crate) fn at_prompt(&self) -> bool {
        const SHELLS: [&str; 12] = [
            "sh",
            "bash",
            "zsh",
            "fish",
            "dash",
            "ksh",
            "tcsh",
            "csh",
            "nu",
            "pwsh",
            "powershell",
            "cmd",
        ];
        // `sh -c …` runs a program and has no prompt.
        !self.meta.argv.iter().any(|a| a == "-c" || a == "/c")
            && self.foreground().is_some_and(|(pid, name)| {
                Some(pid as u32) == self.pid && SHELLS.contains(&name.trim_start_matches('-'))
            })
    }

    #[cfg(unix)]
    pub(crate) fn foreground(&self) -> Option<(i32, String)> {
        let io = self.io.lock();
        let pid = io.as_ref()?.master.as_ref()?.process_group_leader()?;
        drop(io);
        let out = std::process::Command::new("ps")
            .args(["-o", "comm=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let name = name.rsplit('/').next().unwrap_or(&name).to_string();
        Some((pid, name))
    }

    /// Also `true` when it cannot be told in `wait`.
    #[cfg(unix)]
    pub(crate) fn may_be_live(&self, wait: std::time::Duration) -> bool {
        self.exited.try_lock_for(wait).is_none_or(|e| e.is_none())
    }

    /// The `pty_list` entry. No foreground program: that costs a `ps` per session, and the list is
    /// asked for on every connect, tab operation and sidebar refresh (#110); `pty_info` has it.
    pub fn summary(&self) -> Value {
        let (cols, rows) = *self.size.lock();
        let mut v = json!({
            "cols": cols,
            "rows": rows,
            "pty": self.id,
            "cwd": self.meta.cwd,
            "argv": self.meta.argv,
            "scope": self.meta.scope,
            "title": *self.title.lock(),
            "created_at": self.meta.created_at,
            "exited": self.exited().map(|c| self.ended().json(c)),
            "pid": self.pid,
        });
        if self.input.lost() && self.exited().is_none() {
            v["input_lost"] = json!(true);
        }
        if self.left_behind() {
            v["login_over"] = json!(true);
        }
        // Lost and not acted on: `restored` once a new shell runs where it was.
        if let Some(back) = self.back() {
            v["returned"] = json!({
                "at_ms": back.at_ms,
                "cwd": back.cwd,
                "restored": self.exited().is_none(),
                "command": back.command(),
            });
        }
        v
    }

    /// [`summary`](Self::summary) plus the foreground program (`pty_info`, one terminal).
    pub fn info_summary(&self) -> Value {
        let mut v = self.summary();
        v["fg"] = json!(
            self.foreground()
                .map(|(pid, name)| json!({"pid": pid, "name": name}))
        );
        v
    }

    /// Current working directory of the child (macOS/Linux via `lsof`). Windows does not expose
    /// another process's directory; the terminal learns it from the shell's OSC 7/9;9 instead.
    #[cfg(windows)]
    pub async fn cwd_now(&self) -> Option<String> {
        None
    }

    #[cfg(unix)]
    pub async fn cwd_now(&self) -> Option<String> {
        if let Some(iso) = self.iso.clone() {
            return tokio::task::spawn_blocking(move || iso.cwd().ok())
                .await
                .ok()
                .flatten();
        }
        let pid = self.pid?;
        let fut = tokio::process::Command::new("lsof")
            .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
            .output();
        let out = tokio::time::timeout(Duration::from_secs(1), fut)
            .await
            .ok()?
            .ok()?;
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|l| l.strip_prefix('n').map(str::to_string))
    }
}

/// End the tree of terminal `id`: its tag (Linux), the members recorded under it while the
/// shell ran, and the shell's own tree (macOS and Windows cannot read another process's
/// environment, see `atlas_core::hygiene`). Reaps by exact `(pid, start)` only.
fn reap_session_tree(scroll_dir: &std::path::Path, id: &str) {
    let reg = atlas_core::hygiene::Registry::in_existing(&crate::paths::hygiene_base(scroll_dir));
    let _ = reg.reap_session(id, atlas_core::hygiene::GRACE);
}
