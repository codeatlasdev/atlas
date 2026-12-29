//! Why the last hostd ended, told at the next start from what it left behind.

use std::path::Path;

use atlas_core::machine::incidents::Incident;
use atlas_i18n::t_in;
use serde::{Deserialize, Serialize};

/// What a running hostd keeps about itself, for whoever starts after it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub pid: u32,
    /// [`atlas_core::sys::boot_id`].
    pub boot: String,
    pub version: String,
    pub started_ms: u64,
    /// The last time the runtime answered.
    pub beat_ms: u64,
    /// Ended on purpose: idle, `--stop`, `shutdown` or a hand-over to a new version.
    pub clean: bool,
    /// The daemon left on a panic or an error of its own.
    pub panicked: bool,
    /// The last panic that only turned a part off: its crash report is not an end.
    pub caught_ms: u64,
    /// A part was being turned back on.
    pub starting: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Clean,
    Crash,
    /// Ended from outside with no chance to say anything: `kill -9`, a force quit of the process.
    Signal,
    OutOfMemory,
    Reboot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Holder {
    pub name: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct End {
    pub cause: Cause,
    pub pid: u32,
    pub version: String,
    /// The last time it was known alive (unix ms).
    pub at_ms: u64,
    /// Who held the most memory, when the machine recorder or the OS saw it.
    pub held: Option<Holder>,
}

impl End {
    /// Ended without meaning to: counts towards a crash loop.
    pub fn unclean(&self) -> bool {
        !matches!(self.cause, Cause::Clean | Cause::Reboot)
    }

    /// The line for the app's card (`hostd-exited:` in `app.log`); `None` for an end nobody has to hear of. It
    /// carries the end itself, so whoever shows it words it in the person's language ([`summary`]).
    pub fn incident(&self) -> Option<String> {
        if matches!(self.cause, Cause::Clean | Cause::Reboot) {
            return None;
        }
        Some(format!("{END}{}", serde_json::to_string(self).ok()?))
    }

    /// What a person reads about this end, in `tag`; `None` when there is nothing to tell.
    pub fn sentence(&self, tag: &str) -> Option<String> {
        Some(match (self.cause, &self.held) {
            (Cause::Clean | Cause::Reboot, _) => return None,
            (Cause::Crash, _) => t_in!(tag, "cmd_hostd_end_crash"),
            (Cause::Signal, _) => t_in!(tag, "cmd_hostd_end_signal"),
            (Cause::OutOfMemory, Some(h)) => t_in!(
                tag,
                "cmd_hostd_end_memory_held",
                name = h.name.clone(),
                size = format!("{:.1} GB", h.bytes as f64 / 1e9)
            ),
            (Cause::OutOfMemory, None) => t_in!(tag, "cmd_hostd_end_memory"),
        })
    }
}

/// Starts the detail of an incident line that is an [`End`].
const END: &str = "end=";

/// What the card says for the detail of an incident line, in `tag`; a line that is not an end is shown as written.
pub fn summary(detail: &str, tag: &str) -> String {
    detail
        .strip_prefix(END)
        .and_then(|json| serde_json::from_str::<End>(json).ok())
        .and_then(|end| end.sentence(tag))
        .unwrap_or_else(|| detail.to_string())
}

/// An incident this close to the last sign of life is the one that ended it.
const NEAR_MS: u64 = 2 * 60 * 1000;

pub fn classify(run: &Run, boot: &str, crashed_ms: Option<u64>, memory: &[Incident]) -> End {
    let oom = memory
        .iter()
        .find(|i| i.short_of_memory && i.at.abs_diff(run.beat_ms) <= NEAR_MS);
    let cause = if run.clean {
        Cause::Clean
    } else if run.panicked || crashed_ms.is_some_and(|at| at > run.caught_ms) {
        Cause::Crash
    } else if oom.is_some() {
        Cause::OutOfMemory
    } else if !atlas_core::sys::same_boot(&run.boot, boot) {
        Cause::Reboot
    } else {
        Cause::Signal
    };
    let held = (cause == Cause::OutOfMemory)
        .then_some(oom)
        .flatten()
        .and_then(holder);
    End {
        cause,
        pid: run.pid,
        version: run.version.clone(),
        at_ms: run.beat_ms,
        held,
    }
}

fn holder(i: &Incident) -> Option<Holder> {
    i.before
        .last()
        .and_then(|f| f.consumers.first())
        .map(|c| Holder {
            name: c.name.clone(),
            bytes: c.mem,
        })
        .or_else(|| {
            i.top.first().map(|p| Holder {
                name: p.name.clone(),
                bytes: p.mem,
            })
        })
}

/// When process `pid` last wrote a crash report since `since_ms` (`crash-<unix_ms>-<pid>[-n].toml`).
pub fn crash_report(dir: &Path, pid: u32, since_ms: u64) -> Option<u64> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let mut parts = name
                .strip_prefix("crash-")?
                .strip_suffix(".toml")?
                .split('-');
            let at: u64 = parts.next()?.parse().ok()?;
            (parts.next()?.parse() == Ok(pid) && at >= since_ms).then_some(at)
        })
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> Run {
        Run {
            pid: 7,
            boot: "1000".into(),
            beat_ms: 10_000_000,
            ..Run::default()
        }
    }

    fn short(at: u64) -> Incident {
        Incident {
            at,
            source: "jetsam",
            short_of_memory: true,
            killed: 1,
            reasons: Default::default(),
            free_bytes: None,
            compressed_bytes: None,
            top: vec![atlas_core::machine::incidents::Program {
                name: "bun".into(),
                processes: 9,
                mem: 3_000_000_000,
            }],
            before: vec![],
        }
    }

    #[test]
    fn a_clean_exit_a_crash_a_signal_a_full_memory_and_a_reboot_are_told_apart() {
        let cause = |r: &Run, boot: &str, crash: Option<u64>, mem: &[Incident]| {
            classify(r, boot, crash, mem).cause
        };
        let r = run();
        assert_eq!(
            cause(
                &Run {
                    clean: true,
                    ..run()
                },
                "9000",
                None,
                &[]
            ),
            Cause::Clean
        );
        assert_eq!(cause(&r, "1000", Some(5), &[]), Cause::Crash);
        assert_eq!(cause(&r, "1000", None, &[]), Cause::Signal);
        assert_eq!(cause(&r, "9000", None, &[]), Cause::Reboot);
        let oom = classify(&r, "1000", None, &[short(r.beat_ms + 1000)]);
        assert_eq!(oom.cause, Cause::OutOfMemory);
        assert_eq!(
            cause(&r, "1000", None, &[short(1)]),
            Cause::Signal,
            "long ago"
        );
        let part = Run {
            caught_ms: 9,
            ..run()
        };
        assert_eq!(
            cause(&part, "1000", Some(9), &[]),
            Cause::Signal,
            "that panic was survived"
        );
    }

    /// The app's card: from the line in `app.log` to the words, in both languages.
    #[test]
    fn how_the_terminal_host_ended_is_told_in_the_apps_language() {
        let r = run();
        let line = classify(&r, "1000", None, &[short(r.beat_ms)])
            .incident()
            .unwrap();
        for tag in ["en", "pt-BR"] {
            assert_eq!(
                summary(&line, tag),
                t_in!(
                    tag,
                    "cmd_hostd_end_memory_held",
                    name = "bun",
                    size = "3.0 GB"
                ),
                "{tag}"
            );
        }
        assert_ne!(summary(&line, "en"), summary(&line, "pt-BR"));
        assert_eq!(summary("hostd closed", "pt-BR"), "hostd closed");
    }

    #[test]
    fn a_crash_report_is_matched_by_process_and_time() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("crash-500-7.toml"), "").unwrap();
        std::fs::write(d.path().join("crash-900-8.toml"), "").unwrap();
        assert_eq!(crash_report(d.path(), 7, 100), Some(500));
        assert_eq!(crash_report(d.path(), 7, 600), None);
        assert_eq!(crash_report(d.path(), 9, 0), None);
    }
}
