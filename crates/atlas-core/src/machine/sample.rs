//! The live process table with what each process uses, for [`super::why`].

use super::why::{Sample, program};
use crate::{agents, procs, project_root};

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
    for s in &mut samples {
        if agents::by_bin(&program(s)).is_some() {
            s.project = project_of(s.pid);
        }
    }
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
