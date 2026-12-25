//! The last times the computer ran out of memory, from what the OS wrote down: macOS `JetsamEvent` reports, the
//! Linux kernel log. Neither names a command or a session, so programs are named and nothing more is claimed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::recorder::{self, Frame, Report, SAME_MS, Saved};

/// Programs listed per incident, the biggest first.
const TOP: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Program {
    pub name: String,
    pub processes: usize,
    pub mem: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Incident {
    /// Unix milliseconds.
    pub at: u64,
    /// `jetsam` (macOS), `oom` (Linux) or `atlas` (the recorder saw critical pressure and the OS wrote nothing).
    pub source: &'static str,
    /// The computer as a whole was short: `false` when every process ended had only passed a limit of its own.
    pub short_of_memory: bool,
    /// Processes the OS ended.
    pub killed: usize,
    /// Why, as the OS words it (`low-swap`), with how many each.
    pub reasons: BTreeMap<String, usize>,
    pub free_bytes: Option<u64>,
    pub compressed_bytes: Option<u64>,
    /// macOS: what held the memory then. Linux: what was ended (the log lists nothing else).
    pub top: Vec<Program>,
    /// Who held the memory in the minutes before, from the recorder of `atlas hostd`; empty when it was not running.
    pub before: Vec<Frame>,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Incidents {
    /// Newest first.
    pub incidents: Vec<Incident>,
    /// Reports the OS has and would not let this user read.
    pub unreadable: usize,
}

/// Incidents returned at most.
const LAST: usize = 10;

/// What this OS kept, with what the recorder of `atlas hostd` kept of the same moments. Windows: the recorder only.
pub fn read() -> Incidents {
    let mut found = imp::read();
    let saved = recorder::saved(&recorder::dir(&crate::paths::atlas_home()));
    found.incidents = merge(found.incidents, saved);
    found.incidents.sort_by_key(|i| std::cmp::Reverse(i.at));
    found.incidents.truncate(LAST);
    found
}

/// Looks for a new out-of-memory report without reading what it already saw and without starting a process.
#[derive(Default)]
pub struct Watch {
    seen: imp::Seen,
}

impl Watch {
    /// What the recorder is told (see [`Report`]); `None` where the OS writes nothing Atlas can watch.
    pub fn look(&mut self) -> Option<Report> {
        imp::look(&mut self.seen)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::PathBuf;
    use std::time::UNIX_EPOCH;

    use super::{Incidents, Report, jetsam};

    /// Modification time (ms) and path of every `JetsamEvent` report.
    fn reports() -> Vec<(u64, PathBuf)> {
        let system = PathBuf::from("/Library/Logs/DiagnosticReports");
        let own = dirs::home_dir().map(|h| h.join("Library/Logs/DiagnosticReports"));
        std::iter::once(system)
            .chain(own)
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flat_map(|entries| entries.flatten())
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with("JetsamEvent") && name.ends_with(".ips")
            })
            .filter_map(|e| {
                let at = e.metadata().ok()?.modified().ok()?;
                let ms = at.duration_since(UNIX_EPOCH).ok()?.as_millis();
                Some((u64::try_from(ms).ok()?, e.path()))
            })
            .collect()
    }

    pub(super) fn read() -> Incidents {
        let mut found = Incidents::default();
        for (_, path) in reports() {
            match std::fs::read_to_string(path) {
                Ok(report) => found.incidents.extend(jetsam(&report)),
                Err(_) => found.unreadable += 1,
            }
        }
        found
    }

    #[derive(Default)]
    pub(super) struct Seen {
        /// The newest modification time looked at.
        newest: u64,
        /// The newest report of the computer running out, `marker` 0 before there is one.
        last: (u64, u64),
    }

    pub(super) fn look(seen: &mut Seen) -> Option<Report> {
        let mut new: Vec<_> = reports()
            .into_iter()
            .filter(|(at, _)| *at > seen.newest)
            .collect();
        new.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        if let Some((newest, _)) = new.first() {
            seen.newest = *newest;
        }
        // A process over its own limit is not the computer running out.
        let short = new.iter().find_map(|(written, path)| {
            let i = jetsam(&std::fs::read_to_string(path).ok()?)?;
            i.short_of_memory.then_some((*written, i.at))
        });
        seen.last = short.unwrap_or(seen.last);
        let (marker, at) = seen.last;
        Some(Report { marker, at })
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{Incidents, Report, oom};

    #[derive(Default)]
    pub(super) struct Seen;

    /// The kernel's count of OOM kills since boot: a file read, where the journal would take a process.
    pub(super) fn look(_: &mut Seen) -> Option<Report> {
        let vmstat = std::fs::read_to_string("/proc/vmstat").ok()?;
        let marker = vmstat
            .lines()
            .find_map(|l| l.strip_prefix("oom_kill "))?
            .trim()
            .parse()
            .ok()?;
        Some(Report {
            marker,
            at: crate::heavy::now_ms(),
        })
    }

    pub(super) fn read() -> Incidents {
        // `_TRANSPORT=kernel`, not `-k`: a freeze that ended in a reboot is in an earlier boot.
        let Ok(out) = std::process::Command::new("journalctl")
            .args(["_TRANSPORT=kernel", "-o", "short-unix", "--no-pager"])
            .args(["-g", "Killed process"])
            .env("LC_ALL", "C")
            .output()
        else {
            return Incidents::default();
        };
        // A user outside the journal's groups gets an empty answer and this hint.
        let hidden = String::from_utf8_lossy(&out.stderr).contains("not seeing messages");
        Incidents {
            incidents: oom(&String::from_utf8_lossy(&out.stdout)),
            unreadable: usize::from(hidden),
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod imp {
    pub(super) fn read() -> super::Incidents {
        super::Incidents::default()
    }

    #[derive(Default)]
    pub(super) struct Seen;

    pub(super) fn look(_: &mut Seen) -> Option<super::Report> {
        None
    }
}

/// The biggest first, at most [`TOP`].
fn top(programs: BTreeMap<String, (usize, u64)>) -> Vec<Program> {
    let mut top: Vec<Program> = programs
        .into_iter()
        .map(|(name, (processes, mem))| Program {
            name,
            processes,
            mem,
        })
        .collect();
    top.sort_by_key(|p| std::cmp::Reverse(p.mem));
    top.truncate(TOP);
    top
}

#[derive(Deserialize)]
struct Header {
    timestamp: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Body {
    memory_status: MemoryStatus,
    processes: Vec<Process>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryStatus {
    page_size: u64,
    compressor_size: Option<u64>,
    memory_pages: Pages,
}

#[derive(Deserialize)]
struct Pages {
    free: Option<u64>,
}

#[derive(Deserialize)]
struct Process {
    name: String,
    rpages: u64,
    /// Present on the processes the OS ended.
    reason: Option<String>,
}

/// The OS's incidents with what the recorder kept: one and the same when they are [`SAME_MS`] apart.
fn merge(mut os: Vec<Incident>, saved: Vec<Saved>) -> Vec<Incident> {
    for s in saved {
        match os
            .iter_mut()
            .find(|i| i.short_of_memory && i.before.is_empty() && i.at.abs_diff(s.at) < SAME_MS)
        {
            Some(i) => i.before = s.before,
            None => os.push(Incident {
                at: s.at,
                source: "atlas",
                short_of_memory: true,
                killed: 0,
                reasons: BTreeMap::new(),
                free_bytes: None,
                compressed_bytes: None,
                top: Vec::new(),
                before: s.before,
            }),
        }
    }
    os
}

/// One `JetsamEvent-*.ips`: a header line and a JSON body. `None` when it is not one.
pub fn jetsam(report: &str) -> Option<Incident> {
    let (header, body) = report.split_once('\n')?;
    let header: Header = serde_json::from_str(header).ok()?;
    let body: Body = serde_json::from_str(body).ok()?;
    // `2026-12-25 06:31:35.00 -0300`
    let at = jiff::Timestamp::strptime("%Y-%m-%d %H:%M:%S%.f %z", &header.timestamp).ok()?;
    let page = body.memory_status.page_size;
    let mut programs: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut reasons = BTreeMap::new();
    for p in body.processes {
        if let Some(r) = p.reason {
            *reasons.entry(r).or_insert(0) += 1;
        }
        let program = programs.entry(p.name).or_default();
        program.0 += 1;
        program.1 += p.rpages * page;
    }
    Some(Incident {
        at: u64::try_from(at.as_millisecond()).ok()?,
        source: "jetsam",
        short_of_memory: reasons
            .keys()
            .any(|r| !matches!(r.as_str(), "per-process-limit" | "highwater" | "idle-exit")),
        killed: reasons.values().sum(),
        reasons,
        free_bytes: body.memory_status.memory_pages.free.map(|n| n * page),
        compressed_bytes: body.memory_status.compressor_size.map(|n| n * page),
        top: top(programs),
        before: Vec::new(),
    })
}

/// `(unix ms, comm, anon + file + shmem bytes)` of a kernel kill line.
fn kill(line: &str) -> Option<(u64, &str, u64)> {
    let at: f64 = line.split_whitespace().next()?.parse().ok()?;
    let (_, rest) = line.split_once("Killed process ")?;
    let (_, rest) = rest.split_once('(')?;
    let (comm, rest) = rest.rsplit_once(") total-vm:")?;
    let kb = |key: &str| -> u64 {
        rest.split_once(key)
            .and_then(|(_, v)| v.split_once("kB"))
            .and_then(|(v, _)| v.parse().ok())
            .unwrap_or(0)
    };
    let mem = (kb("anon-rss:") + kb("file-rss:") + kb("shmem-rss:")) * 1024;
    Some(((at * 1000.0) as u64, comm, mem))
}

/// The kills of a kernel log in `journalctl -o short-unix` form; those a minute apart are one incident.
pub fn oom(log: &str) -> Vec<Incident> {
    let mut out: Vec<Incident> = Vec::new();
    let mut programs: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut last = 0;
    for (at, comm, mem) in log.lines().filter_map(kill) {
        if out.is_empty() || at.saturating_sub(last) > 60_000 {
            if let Some(done) = out.last_mut() {
                done.top = top(std::mem::take(&mut programs));
            }
            out.push(Incident {
                at,
                source: "oom",
                // A cgroup's limit and the whole machine print the same line after the first words.
                short_of_memory: true,
                killed: 0,
                reasons: BTreeMap::new(),
                free_bytes: None,
                compressed_bytes: None,
                top: Vec::new(),
                before: Vec::new(),
            });
        }
        last = at;
        if let Some(i) = out.last_mut() {
            i.killed += 1;
        }
        let program = programs.entry(comm.to_string()).or_default();
        program.0 += 1;
        program.1 += mem;
    }
    if let Some(done) = out.last_mut() {
        done.top = top(programs);
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report macOS wrote on 2026-12-25, cut to some programs; field names and values are its own.
    const REPORT: &str = include_str!("fixtures/jetsam.ips");

    fn program(name: &str, processes: usize, pages: u64) -> Program {
        Program {
            name: name.into(),
            processes,
            mem: pages * 16384,
        }
    }

    #[test]
    fn a_jetsam_report_says_what_held_the_memory_and_what_was_ended() {
        let i = jetsam(REPORT).expect("an incident");
        // 2026-12-25 06:31:35 -03:00
        assert_eq!(i.at, 1_798_191_095_000);
        assert_eq!(i.source, "jetsam");
        assert_eq!(i.killed, 3);
        assert_eq!(i.reasons, BTreeMap::from([("low-swap".into(), 3)]));
        assert_eq!(i.free_bytes, Some(1154 * 16384));
        assert_eq!(i.compressed_bytes, Some(1_306_153 * 16384));
        assert_eq!(
            i.top[..4],
            [
                program("bun", 63, 1_199_747),
                program("node", 26, 520_984),
                program("tsrs", 2, 379_649),
                program("omp", 10, 340_935),
            ]
        );
    }

    #[test]
    fn a_process_over_its_own_limit_is_not_the_computer_out_of_memory() {
        assert!(jetsam(REPORT).expect("an incident").short_of_memory);
        let own = REPORT.replace("low-swap", "per-process-limit");
        assert!(!jetsam(&own).expect("an incident").short_of_memory);
    }

    #[test]
    fn what_the_recorder_kept_is_who_had_the_memory_in_the_report_of_the_same_moment() {
        let report = jetsam(REPORT).expect("an incident");
        let saved = |at| Saved {
            at,
            before: vec![Frame {
                at: at - 30_000,
                consumers: Vec::new(),
            }],
        };
        let merged = merge(
            vec![report.clone()],
            vec![saved(report.at + 60_000), saved(report.at - 3_600_000)],
        );
        assert_eq!(merged.len(), 2, "{merged:#?}");
        assert_eq!(merged[0].source, "jetsam");
        assert_eq!(merged[0].before[0].at, report.at + 30_000);
        assert_eq!(
            (merged[1].source, merged[1].at, merged[1].short_of_memory),
            ("atlas", report.at - 3_600_000, true)
        );
        assert_eq!(merged[1].before.len(), 1);
    }

    #[test]
    fn what_is_not_a_report_is_no_incident() {
        assert_eq!(jetsam(""), None);
        assert_eq!(jetsam("{\"bug_type\":\"309\"}\n{}"), None);
    }

    // The message is `mm/oom_kill.c`'s format string.
    #[test]
    fn kernel_kills_a_minute_apart_are_one_incident() {
        let line = |at: &str, pid: u32, comm: &str, anon: u64| {
            format!(
                "{at} host kernel: Out of memory: Killed process {pid} ({comm}) total-vm:9000000kB, anon-rss:{anon}kB, file-rss:4kB, shmem-rss:0kB, UID:1000 pgtables:100kB oom_score_adj:0\n"
            )
        };
        let log = [
            line("1000.500000", 1, "bun", 100),
            line("1030.000000", 2, "bun", 200),
            "1031.000000 host kernel: oom_reaper: reaped process 2 (bun)\n".into(),
            line("5000.000000", 3, "Web Content (x)", 50),
        ]
        .concat();
        let got = oom(&log);
        assert_eq!(got.len(), 2, "{got:#?}");
        // Newest first.
        assert_eq!((got[0].at, got[0].killed), (5_000_000, 1));
        assert_eq!(got[0].top[0].name, "Web Content (x)");
        assert_eq!((got[1].at, got[1].killed), (1_000_500, 2));
        assert_eq!(
            got[1].top,
            [Program {
                name: "bun".into(),
                processes: 2,
                mem: 308 * 1024,
            }]
        );
    }
}
