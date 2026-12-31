//! A program the OS runs for this user: a LaunchAgent (macOS) or a `systemd --user` unit (Linux).
//!
//! A process the service manager starts is in a coalition (macOS) or cgroup (Linux) of its own, so ending the app
//! that asked for it does not end it. Registration is per user: a file under the user's own `LaunchAgents` or
//! `systemd/user` folder, loaded into that user's own domain. Nothing here knows about hostd: [`hostd`] does.
//! Every call runs a process and blocks.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use atlas_core::sys::CommandExt;

pub mod hostd;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    Launchd,
    Systemd,
}

impl Manager {
    /// The one of this machine: none on Windows, or on a Linux without a user service manager.
    pub fn here() -> Option<Self> {
        if cfg!(target_os = "macos") {
            Some(Self::Launchd)
        } else if cfg!(target_os = "linux") && ran(systemctl(&["show-environment"])).is_ok() {
            Some(Self::Systemd)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Launchd => "launchd",
            Self::Systemd => "systemd",
        }
    }
}

/// Why the service could not be registered or started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The user turned it off (Login Items, `launchctl disable`, `systemctl mask`): never turned on again for them.
    Disabled,
    /// The service manager or the file system refused; what it said.
    Failed(String),
}

/// One service: what it runs, and the file that says so.
#[derive(Debug, Clone)]
pub struct Service {
    pub manager: Manager,
    /// The launchd label, or the unit's name without `.service`.
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Where its output goes.
    pub log: PathBuf,
    /// The folder the definition file is in.
    pub folder: PathBuf,
    /// macOS: the app this job belongs to, for the name Login Items shows (`AssociatedBundleIdentifiers`).
    pub bundle: Option<String>,
}

impl Service {
    pub fn file(&self) -> PathBuf {
        let ext = match self.manager {
            Manager::Launchd => "plist",
            Manager::Systemd => "service",
        };
        self.folder.join(format!("{}.{ext}", self.label))
    }

    /// The definition file's text. Restarted after a crash, never after a clean exit; stopping the job leaves what
    /// it started running.
    pub fn definition(&self) -> String {
        match self.manager {
            Manager::Launchd => self.plist(),
            Manager::Systemd => self.unit(),
        }
    }

    fn plist(&self) -> String {
        let s = |v: &str| format!("<string>{}</string>", xml(v));
        let args: String = std::iter::once(self.program.to_string_lossy().as_ref())
            .chain(self.args.iter().map(String::as_str))
            .map(|a| format!("\t\t{}\n", s(a)))
            .collect();
        let env: String = self
            .env
            .iter()
            .map(|(k, v)| format!("\t\t<key>{}</key>{}\n", xml(k), s(v)))
            .collect();
        let log = s(&self.log.to_string_lossy());
        let bundle = self.bundle.as_ref().map_or_else(String::new, |b| {
            format!("\t<key>AssociatedBundleIdentifiers</key>{}\n", s(b))
        });
        // `Interactive`: without it launchd throttles the CPU and disk of the job and of every terminal under it.
        // `NumberOfFiles`: launchd's default of 256 is too low for the dev servers that run in those terminals.
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>{label}
{bundle}	<key>ProgramArguments</key>
	<array>
{args}	</array>
	<key>EnvironmentVariables</key>
	<dict>
{env}	</dict>
	<key>RunAtLoad</key><true/>
	<key>KeepAlive</key>
	<dict><key>SuccessfulExit</key><false/></dict>
	<key>AbandonProcessGroup</key><true/>
	<key>ProcessType</key><string>Interactive</string>
	<key>ThrottleInterval</key><integer>1</integer>
	<key>SoftResourceLimits</key>
	<dict><key>NumberOfFiles</key><integer>10240</integer></dict>
	<key>StandardOutPath</key>{log}
	<key>StandardErrorPath</key>{log}
</dict>
</plist>
"#,
            label = s(&self.label),
        )
    }

    fn unit(&self) -> String {
        // `ExecStart` expands `$` and `%`; a quoted word keeps its spaces.
        let q = |v: &str| {
            let v = v
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('%', "%%");
            format!("\"{v}\"")
        };
        let exec: Vec<String> = std::iter::once(self.program.to_string_lossy().as_ref())
            .chain(self.args.iter().map(String::as_str))
            .map(|a| q(&a.replace('$', "$$")))
            .collect();
        let env: String = self
            .env
            .iter()
            .map(|(k, v)| format!("Environment={}\n", q(&format!("{k}={v}"))))
            .collect();
        let log = self.log.to_string_lossy().replace('%', "%%");
        // `OOMPolicy=continue`: a build in a terminal that the kernel ends for memory must not stop the unit.
        format!(
            "[Unit]\nDescription=Atlas terminal host\nStartLimitIntervalSec=0\n\n[Service]\nExecStart={}\n{env}\
             Restart=on-failure\nRestartSec=1\nKillMode=process\nOOMPolicy=continue\nLimitNOFILE=10240\n\
             StandardOutput=append:{log}\nStandardError=append:{log}\n\n[Install]\nWantedBy=default.target\n",
            exec.join(" ")
        )
    }

    pub fn installed(&self) -> bool {
        self.file().is_file()
    }

    /// The program and arguments the installed definition names (systemd: the program alone).
    pub fn installed_command(&self) -> Option<Vec<String>> {
        let text = std::fs::read_to_string(self.file()).ok()?;
        let command = match self.manager {
            Manager::Launchd => {
                let after = text.split_once("<key>ProgramArguments</key>")?.1;
                let array = after.split_once("</array>")?.0;
                array
                    .split("<string>")
                    .skip(1)
                    .filter_map(|s| s.split_once("</string>"))
                    .map(|(s, _)| {
                        s.replace("&lt;", "<")
                            .replace("&gt;", ">")
                            .replace("&amp;", "&")
                    })
                    .collect()
            }
            Manager::Systemd => {
                let after = text.split_once("ExecStart=\"")?.1;
                let program = after.split_once('"')?.0;
                vec![program.replace("$$", "$").replace("%%", "%")]
            }
        };
        Some(command)
    }

    pub fn disabled(&self) -> bool {
        match self.manager {
            Manager::Launchd => ran(launchctl(&["print-disabled", &domain()]))
                .is_ok_and(|out| listed_disabled(&out, &self.label)),
            // `is-enabled` exits non-zero for these, so its words are read, not its status. A unit that was never
            // installed is not one the user turned off.
            Manager::Systemd => {
                let out = systemctl(&["is-enabled", &self.unit_name()]).output();
                let word = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
                self.installed() && word.is_ok_and(|w| w == "masked" || w == "disabled")
            }
        }
    }

    fn unit_name(&self) -> String {
        format!("{}.service", self.label)
    }

    fn target(&self) -> String {
        format!("{}/{}", domain(), self.label)
    }

    pub fn loaded(&self) -> bool {
        match self.manager {
            Manager::Launchd => ran(launchctl(&["print", &self.target()])).is_ok(),
            Manager::Systemd => ran(systemctl(&["cat", &self.unit_name()])).is_ok(),
        }
    }

    /// The pid of the job's own process, while it runs.
    pub fn pid(&self) -> Option<u32> {
        match self.manager {
            Manager::Launchd => {
                let out = ran(launchctl(&["print", &self.target()])).ok()?;
                // The job's own `pid` is one tab deep; nested dictionaries are deeper.
                out.lines()
                    .find_map(|l| l.strip_prefix("\tpid = "))?
                    .trim()
                    .parse()
                    .ok()
            }
            Manager::Systemd => {
                let out = ran(systemctl(&[
                    "show",
                    "-p",
                    "MainPID",
                    "--value",
                    &self.unit_name(),
                ]));
                out.ok()?.trim().parse().ok().filter(|p| *p != 0)
            }
        }
    }

    /// Whether `pid` runs inside this service (its coalition, or its cgroup), however far from the job's own
    /// process it is.
    pub fn contains(&self, pid: u32) -> bool {
        match self.manager {
            Manager::Launchd => {
                let job = self.pid().and_then(atlas_core::sys::coalitions);
                job.is_some() && atlas_core::sys::coalitions(pid) == job
            }
            Manager::Systemd => {
                std::fs::read_to_string(format!("/proc/{pid}/cgroup")).is_ok_and(|c| {
                    c.lines()
                        .any(|l| l.ends_with(&format!("/{}", self.unit_name())))
                })
            }
        }
    }

    /// Write the definition and load it. A loaded job with another definition is unloaded first, which ends only the
    /// job's own process.
    pub fn install(&self) -> Result<(), Problem> {
        if self.disabled() {
            return Err(Problem::Disabled);
        }
        let failed = |e: std::io::Error| Problem::Failed(format!("{}: {e}", self.file().display()));
        let text = self.definition();
        let changed = std::fs::read_to_string(self.file()).ok().as_deref() != Some(&text);
        if changed {
            std::fs::create_dir_all(&self.folder).map_err(failed)?;
            atlas_core::fs::write_atomic(
                &self.file(),
                text.as_bytes(),
                atlas_core::fs::Mode::Exact(0o644),
            )
            .map_err(failed)?;
        }
        match self.manager {
            Manager::Launchd => {
                if changed && self.loaded() {
                    self.unload()?;
                }
                if !self.loaded() {
                    let file = self.file();
                    let done = ran(launchctl(&[
                        "bootstrap",
                        &domain(),
                        &file.to_string_lossy(),
                    ]));
                    // Another client loading it at the same moment is success too.
                    if let Err(why) = done
                        && !self.loaded()
                    {
                        return Err(Problem::Failed(why));
                    }
                }
            }
            Manager::Systemd => {
                if changed {
                    let enabled = ran(systemctl(&["daemon-reload"]))
                        .and_then(|_| ran(systemctl(&["enable", &self.unit_name()])));
                    if let Err(why) = enabled {
                        // Left behind it would read as one the user turned off, and never be tried again.
                        let _ = std::fs::remove_file(self.file());
                        return Err(Problem::Failed(why));
                    }
                }
            }
        }
        Ok(())
    }

    /// Start the job if it is not running. Nothing happens to a running one.
    pub fn start(&self) -> Result<(), Problem> {
        let done = match self.manager {
            Manager::Launchd => ran(launchctl(&["kickstart", &self.target()])),
            Manager::Systemd => ran(systemctl(&["start", &self.unit_name()])),
        };
        done.map(drop).map_err(Problem::Failed)
    }

    /// Stop the job's own process and forget it until the next login or [`install`](Self::install).
    pub fn unload(&self) -> Result<(), Problem> {
        match self.manager {
            Manager::Launchd => {
                let done = ran(launchctl(&["bootout", &self.target()]));
                // `bootout` returns before the job is gone, and a `bootstrap` meanwhile is refused.
                for _ in 0..50 {
                    if !self.loaded() {
                        return Ok(());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                done.map(drop).map_err(Problem::Failed)
            }
            Manager::Systemd => ran(systemctl(&["stop", &self.unit_name()]))
                .map(drop)
                .map_err(Problem::Failed),
        }
    }

    /// Unload it and delete its definition.
    pub fn remove(&self) -> Result<(), Problem> {
        if !self.installed() {
            return Ok(());
        }
        if self.manager == Manager::Systemd {
            let _ = ran(systemctl(&["disable", &self.unit_name()]));
        }
        let unloaded = if self.loaded() { self.unload() } else { Ok(()) };
        std::fs::remove_file(self.file())
            .map_err(|e| Problem::Failed(format!("{}: {e}", self.file().display())))?;
        if self.manager == Manager::Systemd {
            let _ = ran(systemctl(&["daemon-reload"]));
        }
        unloaded
    }
}

/// `launchctl print-disabled`: `"<label>" => disabled` (`true` before macOS 13).
fn listed_disabled(out: &str, label: &str) -> bool {
    let key = format!("\"{label}\" => ");
    out.lines().any(|l| {
        l.trim()
            .strip_prefix(&key)
            .is_some_and(|v| v == "disabled" || v == "true")
    })
}

/// Whether the user's services go on running after the last logout (Linux `loginctl enable-linger`). Only read.
pub fn linger() -> Option<bool> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let user = atlas_core::sys::current_user();
    let mut c = Command::new("loginctl");
    c.no_window()
        .args(["show-user", &user, "-p", "Linger", "--value"]);
    ran(c).ok().map(|o| o.trim() == "yes")
}

#[cfg(unix)]
fn domain() -> String {
    format!("gui/{}", atlas_core::sys::euid())
}

/// launchd does not exist on Windows; [`Manager::here`] never picks it there.
#[cfg(windows)]
fn domain() -> String {
    String::new()
}

fn launchctl(args: &[&str]) -> Command {
    let mut c = Command::new("/bin/launchctl");
    c.no_window().args(args);
    c
}

fn systemctl(args: &[&str]) -> Command {
    let mut c = Command::new("systemctl");
    c.no_window().arg("--user").args(args);
    c
}

/// Its stdout when it succeeded, else what it complained about.
fn ran(mut c: Command) -> Result<String, String> {
    let out = c
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", Path::new(c.get_program()).display()))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    Err(format!(
        "{} {}: {}",
        Path::new(c.get_program()).display(),
        c.get_args()
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

fn xml(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// What `atlas hostd --check --json` and `atlas doctor` say of the keeper that holds the terminals of `dir`
/// (`crate::keeper`). The keys are stable. `hostd`: a hostd serves `dir` now.
#[derive(Debug, Clone, serde::Serialize)]
pub struct KeeperReport {
    pub running: bool,
    pub pid: Option<u32>,
    /// Terminals it holds.
    pub held: Option<u32>,
    /// Whether the turn of a project chat goes on when hostd crashes, is killed or is updated.
    pub chats_survive: bool,
    /// Those the running hostd is still to take back (they run on and are not shown as ended).
    pub missing: Option<u64>,
    /// `unsupported` (Windows: a crash of hostd ends its terminals) | `not_running` | `not_answering` | null.
    pub problem: Option<&'static str>,
}

/// `hostd`: the pid of the one that runs, whose keeper this is.
#[cfg(unix)]
pub fn keeper_report(dir: &std::path::Path, hostd: Option<u32>) -> KeeperReport {
    use crate::keeper::{self, Keeper};
    match Keeper::at(dir).hello() {
        Ok(h) => KeeperReport {
            running: true,
            pid: Some(h.pid),
            held: Some(h.held),
            chats_survive: hostd.is_some_and(|h| keeper::same_identity_as(h, dir)),
            missing: None,
            problem: None,
        },
        Err(_) => {
            let pid = keeper::pid(dir);
            KeeperReport {
                running: false,
                pid,
                held: None,
                chats_survive: false,
                missing: None,
                problem: match pid {
                    Some(_) => Some("not_answering"),
                    None => hostd.map(|_| "not_running"),
                },
            }
        }
    }
}

#[cfg(windows)]
pub fn keeper_report(_dir: &std::path::Path, _hostd: Option<u32>) -> KeeperReport {
    KeeperReport {
        running: false,
        pid: None,
        held: None,
        chats_survive: false,
        missing: None,
        problem: Some("unsupported"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The label must match whole, and `enabled` is not off: a wrong answer would stop registering hostd for good.
    #[test]
    fn a_service_the_user_turned_off_is_read_from_launchctl() {
        let out = "disabled services = {\n\t\t\"dev.atlas.hostd.x\" => disabled\n\t\t\"a\" => disabled\n\t\t\"b\" => enabled\n\t\t\"old\" => true\n\t}\n";
        assert!(listed_disabled(out, "a") && listed_disabled(out, "old"));
        assert!(!listed_disabled(out, "b"));
        assert!(!listed_disabled(out, "dev.atlas.hostd"));
    }

    // A home with `&`, `<` or a space in it must still give a plist launchd loads and a program read back whole.
    #[test]
    fn the_program_is_read_back_from_the_definition_as_written() {
        let tmp = tempfile::tempdir().unwrap();
        for manager in [Manager::Launchd, Manager::Systemd] {
            let svc = Service {
                manager,
                label: "dev.atlas.test.unit".into(),
                program: "/Users/a & <b> $c %d/bin/atlas".into(),
                args: vec!["hostd".into()],
                env: vec![("K".into(), "v&v".into())],
                log: tmp.path().join("log"),
                folder: tmp.path().into(),
                bundle: Some("br.com.codeatlas.atlas".into()),
            };
            std::fs::write(svc.file(), svc.definition()).unwrap();
            let command = svc.installed_command().unwrap();
            assert_eq!(Path::new(&command[0]), svc.program, "{manager:?}");
            if cfg!(target_os = "macos") && manager == Manager::Launchd {
                let lint = Command::new("/usr/bin/plutil")
                    .arg("-lint")
                    .arg(svc.file())
                    .output()
                    .unwrap();
                assert!(lint.status.success(), "{lint:?}");
            }
        }
    }
}
