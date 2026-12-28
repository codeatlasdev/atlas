//! The live process table with what each process uses, for [`super::why`].

use std::collections::HashMap;
use std::time::Instant;

use super::why::{Sample, is_helper, program};
use crate::{agents, procs, project_root, sys};

/// Every process this user can see. Empty when the OS refuses.
pub fn samples() -> Vec<Sample> {
    let usage = imp::usage();
    let mut samples: Vec<Sample> = procs::table()
        .into_iter()
        .filter(|p| p.pid > 0)
        .map(|p| {
            let u = usage.get(&p.pid);
            let session = procs::ENV_READABLE
                .then(|| procs::env_var(p.pid, crate::hygiene::SESSION_ENV))
                .flatten();
            Sample {
                command: u
                    .and_then(|u| u.command.clone())
                    .unwrap_or_else(|| p.name.clone()),
                cpu: u.map_or(0.0, |u| u.cpu),
                mem: u.map_or(0, |u| u.mem),
                session,
                project: None,
                pid: p.pid,
                ppid: p.ppid,
                start: p.start,
                name: p.name,
            }
        })
        .collect();
    adopt_helpers(&mut samples, sys::responsible_pid);
    name_projects(&mut samples);
    samples
}

/// The project `pid` works in; the home folder and what holds it are not one.
fn project_of(pid: u32) -> Option<String> {
    let root = project_root::resolve(&procs::cwd(pid)?);
    let home = dirs::home_dir();
    if root.parent().is_none() || home.is_some_and(|h| h.starts_with(&root)) {
        return None;
    }
    Some(root.file_name()?.to_string_lossy().into_owned())
}

/// The same table read without starting a process, for a recorder that must stay calm when the machine is not: CPU is
/// what each process used since the last call (0 on the first).
#[derive(Default)]
pub struct Quiet {
    cpu_ms: HashMap<(u32, u64), u64>,
    at: Option<Instant>,
    args: Vec<u8>,
}

impl Quiet {
    pub fn samples(&mut self) -> Vec<Sample> {
        let now = Instant::now();
        let elapsed = self.at.map(|at| now.duration_since(at).as_millis() as f64);
        self.at = Some(now);
        let mut seen = HashMap::new();
        let mut samples: Vec<Sample> = procs::table()
            .into_iter()
            .filter(|p| p.pid > 0)
            .map(|p| {
                let key = (p.pid, p.start);
                let used = sys::cpu_ms(p.pid);
                if let Some(used) = used {
                    seen.insert(key, used);
                }
                let cpu = match (used, self.cpu_ms.get(&key), elapsed) {
                    (Some(used), Some(&then), Some(ms)) if ms > 0.0 => {
                        used.saturating_sub(then) as f64 * 100.0 / ms
                    }
                    _ => 0.0,
                };
                let session = procs::ENV_READABLE
                    .then(|| procs::env_var(p.pid, crate::hygiene::SESSION_ENV))
                    .flatten();
                Sample {
                    command: procs::command_line(p.pid, &mut self.args)
                        .unwrap_or_else(|| p.name.clone()),
                    cpu,
                    mem: sys::mem_footprint(p.pid).unwrap_or(0),
                    session,
                    project: None,
                    pid: p.pid,
                    ppid: p.ppid,
                    start: p.start,
                    name: p.name,
                }
            })
            .collect();
        self.cpu_ms = seen;
        adopt_helpers(&mut samples, sys::responsible_pid);
        name_projects(&mut samples);
        samples
    }
}

/// Hand each XPC helper to the app the system holds responsible for it, as if that app had started it.
fn adopt_helpers(samples: &mut [Sample], responsible: impl Fn(u32) -> Option<u32>) {
    for s in samples.iter_mut().filter(|s| s.ppid <= 1 && is_helper(s)) {
        if let Some(app) = responsible(s.pid).filter(|&app| app != s.pid) {
            s.ppid = app;
        }
    }
}

fn name_projects(samples: &mut [Sample]) {
    for s in samples {
        if agents::by_bin(&program(s)).is_some() {
            s.project = project_of(s.pid);
        }
    }
}

struct Usage {
    cpu: f64,
    mem: u64,
    command: Option<String>,
}

#[cfg(unix)]
mod imp {
    use std::collections::HashMap;

    use super::Usage;

    pub(super) fn usage() -> HashMap<u32, Usage> {
        let Ok(out) = std::process::Command::new("ps")
            .args(["-axww", "-o", "pid=,rss=,%cpu=,command="])
            .output()
        else {
            return HashMap::new();
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(parse)
            .collect()
    }

    fn parse(line: &str) -> Option<(u32, Usage)> {
        let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
        let (rss, rest) = rest.trim_start().split_once(char::is_whitespace)?;
        let (cpu, command) = rest.trim_start().split_once(char::is_whitespace)?;
        let pid = pid.parse().ok()?;
        let rss: u64 = rss.parse().ok()?;
        Some((
            pid,
            Usage {
                cpu: cpu.replace(',', ".").parse().ok()?,
                mem: crate::sys::mem_footprint(pid).unwrap_or(rss * 1024),
                command: Some(command.trim().to_string()),
            },
        ))
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_ps_row_keeps_the_whole_command() {
            let (pid, u) = super::parse("  4242   2048  12,5 /a b/node --x  y").unwrap();
            assert_eq!((pid, u.cpu), (4242, 12.5));
            assert_eq!(u.command.as_deref(), Some("/a b/node --x  y"));
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;

    use super::Usage;

    /// Working set, and CPU time over the process's lifetime (what `ps` reports as `%cpu`).
    pub(super) fn usage() -> HashMap<u32, Usage> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        crate::sys::process_rows()
            .into_iter()
            .filter_map(|r| {
                let (cpu_ms, mem) = crate::sys::usage(r.pid)?;
                let started = crate::sys::start_time_secs(r.pid)? * 1000;
                let cpu = cpu_ms as f64 * 100.0 / now.saturating_sub(started).max(1) as f64;
                Some((
                    r.pid,
                    Usage {
                        cpu,
                        mem,
                        command: None,
                    },
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The recorder's budget is under 1 % of one core: one look must cost less than 100 ms at the pressed cadence
    // (every 10 s). The cheapest of several looks, so a loaded CI machine does not fail it; one thread's wall time
    // bounds its CPU time.
    #[test]
    fn a_quiet_look_at_the_real_machine_fits_the_budget() {
        let mut q = Quiet::default();
        let best = (0..5)
            .map(|_| {
                let start = Instant::now();
                assert!(!q.samples().is_empty());
                start.elapsed()
            })
            .min()
            .unwrap();
        assert!(best.as_millis() < 100, "{best:?}");
    }

    #[test]
    fn a_helper_of_launchd_goes_under_the_app_responsible_for_it() {
        let web =
            "/System/X/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent";
        let sample = |pid, ppid, command: &str| Sample {
            pid,
            ppid,
            command: command.into(),
            ..Sample::default()
        };
        let mut samples = [
            sample(11, 1, web),
            sample(12, 1, "node server.js"),
            sample(13, 1, web),
        ];
        adopt_helpers(&mut samples, |pid| (pid != 13).then_some(10));
        // Only helpers move, and one the system says nothing about stays where it was.
        assert_eq!(samples.map(|s| s.ppid), [10, 1, 1]);
    }

    #[test]
    fn a_quiet_look_knows_this_process_its_command_and_its_memory() {
        let me = std::process::id();
        let mut q = Quiet::default();
        let s = q.samples().into_iter().find(|s| s.pid == me).unwrap();
        assert!(s.mem > 0 || cfg!(windows), "{s:?}");
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_stem().unwrap().to_string_lossy().into_owned();
        assert!(s.command.contains(&name), "{}", s.command);
    }
}
