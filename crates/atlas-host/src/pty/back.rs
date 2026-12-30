//! `<id>.return`: what a terminal needs to come back after a reboot, a power loss or the loss of its keeper (#1569).
//! hostd writes it while the terminal runs, only when something changed; a terminal nothing happens in writes nothing.
//! A command in it is only ever run when a person asks: typed at the prompt without Enter, or offered.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant, SystemTime};

use atlas_core::heavy::sh_quote;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Session, bin_path};

/// The format this build writes. A newer one is left alone: not read, not written, not deleted.
const VERSION: u32 = 1;
/// How long an ended program stays unrecorded: at a shutdown the programs may die before hostd is told to.
const ENDED_GRACE: Duration = Duration::from_secs(2);
/// How long the shell is at rest, and the program that registered a command gone, before the command is dropped.
const LEFT_GRACE: Duration = Duration::from_secs(5);
/// A change of the title alone (agents spin it on every frame) is written this often at most.
const TITLE_EVERY: Duration = Duration::from_secs(10);
/// A registered command, all arguments together.
pub(crate) const COMMAND_MAX: usize = 4096;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Resume {
    pub argv: Vec<String>,
    /// The program that registered it `(pid, start)`: when it leaves and the shell is at rest, the command goes too.
    /// `None`: typed at the prompt, or offered after a return; it stays until replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<(u32, u64)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub v: u32,
    /// The boot this was written in: a pid means nothing in another one.
    #[serde(default)]
    pub boot: String,
    /// The terminal's program `(pid, start)`: while it runs, the terminal did not end.
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub start: Option<u64>,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub title: String,
    /// The terminal's own command when it is a shell: what comes back in its place. Empty: the default shell.
    #[serde(default)]
    pub shell: Vec<String>,
    /// The program in front of the shell; empty when the shell is at rest.
    #[serde(default)]
    pub fg: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Resume>,
    #[serde(default)]
    pub ended: bool,
    /// When (ms) the terminal was lost, while what came back was not acted on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<u64>,
    /// The login its program runs in is over (`atlas_core::sys::login_ended`): no process leaves the one it started in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub login_over: bool,
}

/// The record of one session.
#[derive(Default)]
pub(super) struct Track {
    /// `None`: this terminal is not one that comes back (a task's, a pipe), or its file is from a newer version.
    rec: Option<Record>,
    exited_at: Option<Instant>,
    left_at: Option<Instant>,
    saved_at: Option<Instant>,
}

/// A terminal lost while it ran, as it was then.
pub(super) struct Lost {
    pub size: (u16, u16),
    pub title: String,
    pub cwd: String,
    pub track: Track,
}

fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.return"))
}

/// `Err(())`: a file of a newer version. A missing or unreadable one is `Ok(None)`.
fn load(dir: &Path, id: &str) -> Result<Option<Record>, ()> {
    let Ok(data) = std::fs::read(path(dir, id)) else {
        return Ok(None);
    };
    let v: Option<Value> = serde_json::from_slice(&data).ok();
    if v.as_ref()
        .and_then(|v| v["v"].as_u64())
        .is_some_and(|v| v > u64::from(VERSION))
    {
        return Err(());
    }
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

fn save(dir: &Path, id: &str, rec: &Record) {
    let _ = atlas_core::fs::write_atomic(
        &path(dir, id),
        &serde_json::to_vec(rec).unwrap_or_default(),
        atlas_core::fs::Mode::Default,
    );
}

/// Remove the record of a closed terminal, unless it is a newer version's.
pub(super) fn remove(dir: &Path, id: &str) {
    if load(dir, id).is_ok() {
        let _ = std::fs::remove_file(path(dir, id));
    }
}

impl Track {
    pub(super) fn read(dir: &Path, id: &str) -> Self {
        Self {
            rec: load(dir, id).ok().flatten(),
            ..Self::default()
        }
    }
}

/// What a command line may be typed into a terminal: a control character would press keys (Enter runs it).
pub(crate) fn typable(argv: &[String]) -> bool {
    !argv.is_empty() && argv.iter().all(|a| !a.chars().any(char::is_control))
}

/// `argv` as one shell line, the way it is shown and typed.
pub(crate) fn line(argv: &[String]) -> String {
    argv.iter()
        .map(|a| sh_quote(a))
        .collect::<Vec<_>>()
        .join(" ")
}

fn now_ms() -> u64 {
    super::now_ms()
}

/// Whether `argv` is a shell waiting for a person, not a shell running a script.
fn is_shell(argv: &[String]) -> bool {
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
    let Some(first) = argv.first() else {
        return true;
    };
    let name = first.rsplit(['/', '\\']).next().unwrap_or(first);
    let name = name.trim_start_matches('-');
    let name = name.strip_suffix(".exe").unwrap_or(name);
    SHELLS.contains(&name) && argv[1..].iter().all(|a| a.starts_with('-') && a != "-c")
}

/// What a terminal that was lost, or was brought back and not acted on, is to be offered.
pub(crate) struct Back {
    pub at_ms: u64,
    pub cwd: String,
    /// See [`Record::shell`].
    pub shell: Vec<String>,
    /// The registered command.
    pub resume: Option<Vec<String>>,
    /// The program that was in front, when nothing was registered.
    pub typed: Option<Vec<String>>,
}

impl Back {
    fn of(rec: &Record) -> Option<Self> {
        let resume = rec.resume.as_ref().map(|r| r.argv.clone());
        let typed = (resume.is_none() && typable(&rec.fg)).then(|| rec.fg.clone());
        Some(Self {
            at_ms: rec.back?,
            cwd: rec.cwd.clone(),
            shell: rec.shell.clone(),
            resume,
            typed,
        })
    }

    pub(crate) fn command(&self) -> Value {
        let (kind, argv): (&str, &[String]) = match (&self.resume, &self.typed) {
            (Some(a), _) => ("resume", a),
            (None, Some(a)) => ("typed", a),
            (None, None) => ("none", &[]),
        };
        json!({"kind": kind, "argv": argv, "line": line(argv)})
    }
}

impl Session {
    /// Start the record of a terminal that was just started.
    pub(super) fn track_start(&self) {
        let (cols, rows) = *self.size.lock();
        let rec = Record {
            v: VERSION,
            boot: atlas_core::sys::boot_id(),
            pid: self.pid,
            start: self.pid.and_then(atlas_core::procs::start_time),
            cwd: self.meta.cwd.clone(),
            cols,
            rows,
            title: self.title.lock().clone(),
            shell: Some(&self.meta.argv)
                .filter(|a| is_shell(a))
                .cloned()
                .unwrap_or_default(),
            login_over: atlas_core::sys::login_ended(),
            ..Record::default()
        };
        save(&self.dir, &self.id, &rec);
        self.track.lock().rec = Some(rec);
        self.touch();
    }

    /// Something happened here: the next two looks compare the record with the terminal. Two, because what was
    /// typed or printed may come just before the program it announces is the one in front.
    pub(crate) fn touch(&self) {
        self.dirty.store(2, Relaxed);
    }

    /// Whether [`record`](Self::record) has anything to look at; cheap, for every terminal on every tick.
    pub(crate) fn take_touched(&self) -> bool {
        self.dirty
            .try_update(Relaxed, Relaxed, |n| n.checked_sub(1))
            .is_ok()
    }

    /// The process group in front of this terminal; `None` on Windows, which has no such thing.
    pub(crate) fn front_pid(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            let io = self.io.lock();
            let pid = io.as_ref()?.master.as_ref()?.process_group_leader()?;
            u32::try_from(pid).ok()
        }
        #[cfg(windows)]
        None
    }

    /// The command line in front of the shell (empty: the shell is at rest), `None` when it cannot be told.
    fn front_argv(&self) -> Option<Vec<String>> {
        #[cfg(unix)]
        {
            let front = self.front_pid()?;
            let argv = atlas_core::procs::args(front, &mut Vec::new())?;
            Some(if Some(front) == self.pid && is_shell(&argv) {
                Vec::new()
            } else {
                argv
            })
        }
        #[cfg(windows)]
        {
            Some(if is_shell(&self.meta.argv) {
                Vec::new()
            } else {
                self.meta.argv.clone()
            })
        }
    }

    /// Bring the record up to date as of `now`, writing only a change. Blocking.
    pub(crate) fn record(&self, now: Instant) {
        let mut track = self.track.lock();
        let Some(old) = track.rec.clone() else {
            return;
        };
        let mut rec = old.clone();
        if self.exited().is_some() {
            // A cold session never ran here: its record is what brings it back.
            if rec.back.is_some() && self.pid.is_none() {
                return;
            }
            let at = *track.exited_at.get_or_insert(now);
            if now.saturating_duration_since(at) < ENDED_GRACE {
                return self.touch();
            }
            rec.ended = true;
            rec.fg.clear();
            rec.resume = None;
            rec.back = None;
        } else {
            (rec.cols, rec.rows) = *self.size.lock();
            rec.title.clone_from(&self.title.lock());
            if let Some(cwd) = self.pid.and_then(atlas_core::procs::cwd) {
                rec.cwd = cwd.to_string_lossy().into_owned();
            }
            if let Some(fg) = self.front_argv() {
                rec.fg = fg;
            }
            let left = rec.fg.is_empty()
                && rec
                    .resume
                    .as_ref()
                    .and_then(|r| r.by)
                    .is_some_and(|(pid, start)| atlas_core::procs::start_time(pid) != Some(start));
            if left {
                if now.saturating_duration_since(*track.left_at.get_or_insert(now)) < LEFT_GRACE {
                    self.touch();
                } else {
                    rec.resume = None;
                }
            } else {
                track.left_at = None;
            }
        }
        if rec != old {
            let title_only = Record {
                title: old.title.clone(),
                ..rec.clone()
            } == old;
            if title_only
                && track
                    .saved_at
                    .is_some_and(|t| now.saturating_duration_since(t) < TITLE_EVERY)
            {
                return self.touch();
            }
            track.saved_at = Some(now);
            save(&self.dir, &self.id, &rec);
            track.rec = Some(rec);
        }
    }

    /// Store (empty: drop) the command that continues this terminal. The caller has checked who asks.
    pub(crate) fn resume_with(&self, argv: Vec<String>, asker: u32) -> bool {
        let by = self
            .front_pid()
            .filter(|&f| f != asker && Some(f) != self.pid)
            .and_then(|f| Some((f, atlas_core::procs::start_time(f)?)));
        let mut track = self.track.lock();
        let Some(rec) = track.rec.as_mut() else {
            return false;
        };
        let resume = (!argv.is_empty()).then_some(Resume { argv, by });
        if rec.resume != resume {
            rec.resume = resume;
            save(&self.dir, &self.id, rec);
        }
        self.touch();
        true
    }

    /// The login this terminal was opened in is over: kept with it, whichever hostd has it later.
    #[cfg(unix)]
    pub(crate) fn leave_behind(&self) {
        let mut track = self.track.lock();
        if let Some(rec) = track.rec.as_mut()
            && !rec.login_over
        {
            rec.login_over = true;
            save(&self.dir, &self.id, rec);
        }
    }

    /// Whether its program runs in a login that is over while this hostd is in one that goes on.
    pub(crate) fn left_behind(&self) -> bool {
        self.exited().is_none()
            && self.track.lock().rec.as_ref().is_some_and(|r| r.login_over)
            && !atlas_core::sys::login_ended()
    }

    /// What is offered for this terminal: `None` for one that was never lost, or was acted on.
    pub(crate) fn back(&self) -> Option<Back> {
        self.track.lock().rec.as_ref().and_then(Back::of)
    }

    /// The offer was taken or put away.
    pub(crate) fn back_done(&self) {
        let mut track = self.track.lock();
        if let Some(rec) = track.rec.as_mut()
            && rec.back.take().is_some()
        {
            rec.resume = None;
            save(&self.dir, &self.id, rec);
        }
        drop(track);
        self.touch();
    }

    /// The new shell of a terminal that came back keeps what is still to be offered.
    pub(super) fn carry_back(&self, lost: &Session) {
        let Some(old) = lost.track.lock().rec.clone() else {
            return;
        };
        let mut track = self.track.lock();
        if let Some(rec) = track.rec.as_mut() {
            rec.back = old.back;
            rec.resume = old.resume.map(|r| Resume { by: None, ..r });
            rec.fg = old.fg;
            save(&self.dir, &self.id, rec);
        }
    }

    /// `Session::cold`'s part: `None` hides the terminal (a newer version's record), `Some(Some(_))` says it was lost
    /// while running.
    pub(super) fn lost(dir: &Path, id: &str) -> Option<Option<Lost>> {
        let rec = load(dir, id).ok()?;
        let Some(mut rec) = rec.filter(|r| !r.ended) else {
            return Some(None);
        };
        // Still running (no keeper held it): not a terminal that came back.
        if atlas_core::sys::same_boot(&rec.boot, &atlas_core::sys::boot_id())
            && rec.start.is_some()
            && rec.pid.and_then(atlas_core::procs::start_time) == rec.start
        {
            return Some(None);
        }
        rec.back.get_or_insert_with(|| {
            std::fs::metadata(bin_path(dir, id))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or_else(now_ms, |d| d.as_millis() as u64)
        });
        Some(Some(Lost {
            size: (rec.cols, rec.rows),
            title: rec.title.clone(),
            cwd: rec.cwd.clone(),
            track: Track {
                rec: Some(rec),
                ..Track::default()
            },
        }))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::protocol::{Mode, PtyCreate};

    /// Agents spin their title on every frame: that alone must not rewrite the record each second.
    #[tokio::test]
    async fn a_title_alone_is_written_at_most_every_ten_seconds() {
        let _probe = atlas_core::login_env::install(atlas_core::login_env::Probe {
            shell: "/bin/sh".into(),
            source: "default",
            flags: None,
            error: None,
            took_ms: 0,
            vars: vec![("PATH".into(), "/usr/bin:/bin".into())],
        });
        let dir = tempfile::tempdir().unwrap();
        let s = Session::spawn(
            PtyCreate {
                cwd: dir.path().to_string_lossy().into_owned(),
                argv: vec!["/bin/sleep".into(), "30".into()],
                env: Default::default(),
                cols: 80,
                rows: 24,
                scope: Default::default(),
                title: None,
                mode: Mode::Pty,
            },
            dir.path(),
        )
        .unwrap();
        let written = || load(dir.path(), &s.id).unwrap().unwrap().title;
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        *s.title.lock() = "frame 1".into();
        s.record(at(0));
        assert_eq!(written(), "frame 1");
        *s.title.lock() = "frame 2".into();
        s.record(at(9));
        assert_eq!(written(), "frame 1");
        assert!(s.take_touched(), "it is looked at again");
        s.record(at(10));
        assert_eq!(written(), "frame 2");
        s.kill().await;
    }
}
