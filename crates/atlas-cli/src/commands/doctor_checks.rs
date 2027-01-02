//! Plain `atlas doctor`: the first-run checks #265 asked for. Is `atlas` reachable from a new
//! terminal (the login shell's `PATH`, probed like the app does) and from this one, is Atlas
//! Desktop installed and on the CLI's version, does the terminal host answer. Each check says
//! what is wrong and the one command that fixes it. Facts are gathered once ([`Facts::gather`]);
//! [`evaluate`] is pure, so tests feed it a machine.

use std::path::{Path, PathBuf};

use atlas_i18n::t_in;
use atlas_look::{Mark, Out};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
    /// The command (or step) that fixes it; `None` when nothing is wrong.
    pub fix: Option<String>,
}

/// What the checks look at.
#[derive(Debug, Clone)]
pub struct Facts {
    /// `~/.atlas/bin`.
    pub install_dir: PathBuf,
    pub cli_version: String,
    /// `PATH` of a new terminal (the login shell's), `None` when the probe failed.
    pub login_path: Option<String>,
    /// Why the login-shell probe failed.
    pub login_error: Option<Why>,
    /// `PATH` of this process.
    pub process_path: Option<String>,
    /// The `atlas` that `PATH` resolves first in a new terminal (`None`: not found).
    pub login_atlas: Option<PathBuf>,
    /// Desktop app: path and its version, if installed.
    pub app: Option<(PathBuf, Option<String>)>,
    /// A graphical session (Linux) or always true on macOS/Windows.
    pub gui: bool,
    /// hostd answered the handshake; `Err` carries why not.
    pub hostd: Result<(), Why>,
    /// Who runs the terminal host; `None` where it is not meant to be an OS service.
    pub service: Option<Service>,
    /// What hostd recorded about its own health.
    pub care: Option<atlas_host::care::Report>,
    /// The `keeper.problem` of `atlas hostd --check --json` while a hostd runs: its crash would end the terminals.
    pub keeper: Option<&'static str>,
    /// Whether the local proxy's URLs are https (#875).
    pub https: Https,
    /// Installed skill copies that are outdated or no longer shipped; `Err` carries why they
    /// could not be read.
    pub stale_skills: Result<Vec<PathBuf>, Why>,
    /// The agents whose hooks, plugin or MCP entry are not what this atlas writes.
    pub stale_agents: Vec<&'static str>,
}

/// The terminal host's LaunchAgent or systemd unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub manager: &'static str,
    /// The `problem` code of `atlas hostd --check --json`, its detail and the command that fixes it.
    pub problem: Option<String>,
    pub detail: String,
    pub fix: Option<String>,
}

/// The local proxy's https: on once `atlas dev proxy trust` installed its CA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Https {
    Trusted,
    Untrusted,
    /// `ATLAS_PROXY_TLS=0`.
    Off,
}

/// Why a probe of the machine failed. The causes this binary words are messages; what the system said (an I/O
/// error, a refused connection) is shown as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    RegistryUnreadable,
    ProbeDidNotRun,
    ShellStart { shell: String, error: String },
    ShellSilent { shell: String, secs: u64 },
    ShellNoPath { shell: String },
    HostdSilent { secs: u64 },
    Other(String),
}

impl Why {
    fn text(&self, tag: &str) -> String {
        match self {
            Self::RegistryUnreadable => t_in!(tag, "cmd_misc_dc_why_registry"),
            Self::ProbeDidNotRun => t_in!(tag, "cmd_misc_dc_why_probe_not_run"),
            Self::ShellStart { shell, error } => {
                t_in!(
                    tag,
                    "cmd_misc_dc_why_start_failed",
                    shell = shell,
                    error = error
                )
            }
            Self::ShellSilent { shell, secs } => {
                t_in!(
                    tag,
                    "cmd_misc_dc_why_shell_silent",
                    shell = shell,
                    secs = *secs
                )
            }
            Self::ShellNoPath { shell } => {
                t_in!(tag, "cmd_misc_dc_why_shell_no_path", shell = shell)
            }
            Self::HostdSilent { secs } => {
                t_in!(tag, "cmd_misc_dc_why_hostd_silent", secs = *secs)
            }
            Self::Other(text) => text.clone(),
        }
    }
}

/// The installer line a machine without `atlas` on its PATH runs again.
#[cfg(not(windows))]
const INSTALL_COMMAND: &str = "curl -fsSL https://atlas.codeatlas.com.br/install.sh | sh";
#[cfg(windows)]
const INSTALL_COMMAND: &str = "irm https://atlas.codeatlas.com.br/install.ps1 | iex";

/// Whether `found` (the `atlas` a new terminal runs) is this install: under `~/.atlas/bin`, or the
/// `~/.local/bin/atlas` link install makes. Windows compares like Windows: any case, `/` or `\`.
fn is_this_install(found: &Path, install_dir: &Path) -> bool {
    if cfg!(windows) {
        return super::doctor_winpath::is_under_win(
            &found.to_string_lossy(),
            &install_dir.to_string_lossy(),
        );
    }
    found.starts_with(install_dir) || found.ends_with(".local/bin/atlas")
}

fn on_path(path: Option<&str>, dir: &Path) -> bool {
    path.is_some_and(|p| std::env::split_paths(p).any(|e| e == dir))
}

/// The checks in English: what `--json` prints, whatever the display language.
pub fn evaluate(f: &Facts) -> Vec<Check> {
    evaluate_in("en", f)
}

/// The checks with `detail` and `fix` in `tag`; `name` is a stable id in every language.
pub fn evaluate_in(tag: &str, f: &Facts) -> Vec<Check> {
    let mut v = Vec::new();
    let dir = f.install_dir.display().to_string();

    // A new terminal: what users hit after the installer ("command not found", #265).
    v.push(match (&f.login_path, &f.login_atlas) {
        (None, _) => Check {
            name: "new terminal",
            status: Status::Warn,
            detail: t_in!(
                tag,
                "cmd_misc_dc_probe_failed",
                why = f
                    .login_error
                    .as_ref()
                    .map_or_else(|| t_in!(tag, "cmd_misc_dc_unknown_error"), |w| w.text(tag))
            ),
            fix: Some(t_in!(tag, "cmd_misc_dc_probe_failed_fix")),
        },
        // This install, directly or through the `~/.local/bin/atlas` link install makes.
        (Some(_), Some(found)) if is_this_install(found, &f.install_dir) => Check {
            name: "new terminal",
            status: Status::Ok,
            detail: t_in!(
                tag,
                "cmd_misc_dc_atlas_found",
                path = found.display().to_string()
            ),
            fix: None,
        },
        (Some(_), Some(found)) => Check {
            name: "new terminal",
            status: Status::Warn,
            detail: t_in!(
                tag,
                "cmd_misc_dc_atlas_elsewhere",
                found = found.display().to_string()
            ),
            fix: Some(t_in!(
                tag,
                "cmd_misc_dc_atlas_elsewhere_fix",
                dir = &dir,
                found = found.display().to_string()
            )),
        },
        (Some(_), None) => Check {
            name: "new terminal",
            status: Status::Fail,
            detail: t_in!(tag, "cmd_misc_dc_atlas_missing", dir = &dir),
            fix: Some(t_in!(
                tag,
                "cmd_misc_dc_atlas_missing_fix",
                command = INSTALL_COMMAND
            )),
        },
    });

    v.push(if on_path(f.process_path.as_deref(), &f.install_dir) {
        Check {
            name: "this terminal",
            status: Status::Ok,
            detail: t_in!(tag, "cmd_misc_dc_path_ok", dir = &dir),
            fix: None,
        }
    } else {
        Check {
            name: "this terminal",
            status: Status::Warn,
            detail: t_in!(tag, "cmd_misc_dc_path_missing", dir = &dir),
            fix: Some(format!("export PATH=\"{dir}:$PATH\"")),
        }
    });

    v.push(match &f.app {
        Some((p, Some(ver))) if *ver == f.cli_version => Check {
            name: "desktop app",
            status: Status::Ok,
            detail: t_in!(
                tag,
                "cmd_misc_dc_app_ok",
                path = p.display().to_string(),
                version = ver
            ),
            fix: None,
        },
        Some((p, ver)) => Check {
            name: "desktop app",
            status: Status::Warn,
            detail: t_in!(
                tag,
                "cmd_misc_dc_app_mismatch",
                path = p.display().to_string(),
                version = ver
                    .clone()
                    .unwrap_or_else(|| t_in!(tag, "cmd_misc_dc_unknown_version")),
                cli = &f.cli_version
            ),
            fix: Some("atlas update".into()),
        },
        None if f.gui => Check {
            name: "desktop app",
            status: Status::Warn,
            detail: t_in!(tag, "cmd_misc_dc_app_missing"),
            fix: Some("atlas app".into()),
        },
        None => Check {
            name: "desktop app",
            status: Status::Ok,
            detail: t_in!(tag, "cmd_misc_dc_app_none"),
            fix: None,
        },
    });

    v.push(match &f.hostd {
        Ok(()) => Check {
            name: "terminal host",
            status: Status::Ok,
            detail: t_in!(tag, "cmd_misc_dc_host_ok"),
            fix: None,
        },
        Err(why) => Check {
            name: "terminal host",
            status: Status::Warn,
            detail: t_in!(tag, "cmd_misc_dc_host_silent", why = why.text(tag)),
            fix: Some("atlas hostd".into()),
        },
    });

    v.extend(f.service.as_ref().map(|svc| service_check(tag, svc)));
    v.extend(
        f.care
            .as_ref()
            .and_then(|c| super::hostd_care::check(tag, c)),
    );
    v.extend(f.keeper.map(|problem| keeper_check(tag, problem)));

    v.push(match f.https {
        Https::Trusted => Check {
            name: "local https",
            status: Status::Ok,
            detail: t_in!(tag, "cmd_misc_dc_https_ok"),
            fix: None,
        },
        Https::Off => Check {
            name: "local https",
            status: Status::Ok,
            detail: t_in!(tag, "cmd_misc_dc_https_off"),
            fix: None,
        },
        Https::Untrusted => Check {
            name: "local https",
            status: Status::Warn,
            detail: t_in!(tag, "cmd_misc_dc_https_untrusted"),
            fix: Some("atlas dev proxy trust".into()),
        },
    });
    v.push(match &f.stale_skills {
        Ok(stale) if stale.is_empty() => Check {
            name: "skills",
            status: Status::Ok,
            detail: t_in!(tag, "cmd_misc_dc_skills_ok"),
            fix: None,
        },
        Ok(stale) => Check {
            name: "skills",
            status: Status::Warn,
            detail: t_in!(
                tag,
                "cmd_misc_dc_skills_stale",
                paths = stale
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            fix: Some("atlas skills install".into()),
        },
        Err(why) => Check {
            name: "skills",
            status: Status::Warn,
            detail: why.text(tag),
            fix: Some("atlas skills status".into()),
        },
    });
    v.push(agents_check(tag, &f.stale_agents));
    v
}

fn agents_check(tag: &str, stale: &[&str]) -> Check {
    match stale {
        [] => Check {
            name: "agents",
            status: Status::Ok,
            detail: t_in!(tag, "cmd_misc_dc_agents_ok"),
            fix: None,
        },
        stale => Check {
            name: "agents",
            status: Status::Warn,
            detail: t_in!(tag, "cmd_misc_dc_agents_stale", agents = stale.join(", ")),
            fix: Some(
                stale
                    .iter()
                    .map(|agent| format!("atlas setup {agent} --apply"))
                    .collect::<Vec<_>>()
                    .join(" && "),
            ),
        },
    }
}

fn keeper_check(tag: &str, problem: &str) -> Check {
    Check {
        name: "terminal keeper",
        status: Status::Warn,
        detail: match problem {
            "not_answering" => t_in!(tag, "cmd_misc_dc_keeper_silent"),
            _ => t_in!(tag, "cmd_misc_dc_keeper_missing"),
        },
        fix: Some("atlas hostd --upgrade".into()),
    }
}

fn service_check(tag: &str, svc: &Service) -> Check {
    let detail = match svc.problem.as_deref() {
        None => t_in!(tag, "cmd_misc_dc_service_ok", manager = svc.manager),
        Some("disabled") => t_in!(tag, "cmd_misc_dc_service_disabled"),
        Some("not_installed") => t_in!(tag, "cmd_misc_dc_service_missing"),
        Some("program_missing") => t_in!(tag, "cmd_misc_dc_service_program"),
        Some("outside_service") => t_in!(tag, "cmd_misc_dc_service_outside"),
        Some(_) => t_in!(tag, "cmd_misc_dc_service_failed", why = &svc.detail),
    };
    Check {
        name: "host service",
        status: if svc.problem.is_some() {
            Status::Warn
        } else {
            Status::Ok
        },
        detail,
        fix: svc.fix.clone(),
    }
}

/// The label of a check in `tag`; an id this build does not know is shown as it is.
fn label(tag: &str, name: &str) -> String {
    match name {
        "new terminal" => t_in!(tag, "cmd_misc_dc_name_new_terminal"),
        "this terminal" => t_in!(tag, "cmd_misc_dc_name_this_terminal"),
        "desktop app" => t_in!(tag, "cmd_misc_dc_name_desktop_app"),
        "terminal host" => t_in!(tag, "cmd_misc_dc_name_terminal_host"),
        "host service" => t_in!(tag, "cmd_misc_dc_name_host_service"),
        "host health" => t_in!(tag, "cmd_misc_dc_name_host_health"),
        "terminal keeper" => t_in!(tag, "cmd_misc_dc_name_keeper"),
        "local https" => t_in!(tag, "cmd_misc_dc_name_local_https"),
        "skills" => t_in!(tag, "cmd_misc_dc_name_skills"),
        "agents" => t_in!(tag, "cmd_misc_dc_name_agents"),
        other => other.to_string(),
    }
}

/// `detail` with the home folder written `~`.
fn short_paths(detail: &str) -> String {
    let home = atlas_core::paths::home_dir().display().to_string();
    detail.replace(&format!("{home}{}", std::path::MAIN_SEPARATOR), "~/")
}

/// The text `atlas doctor` prints, in `tag`: what needs a person first, each with its command, then what is fine.
pub fn render(out: Out, tag: &str, checks: &[Check]) -> String {
    let mut s = String::new();
    let mut add = |line: String| {
        s.push_str(&line);
        s.push('\n');
    };
    let by = |status: Status| checks.iter().filter(move |c| c.status == status);
    let problems: Vec<&Check> = by(Status::Fail).chain(by(Status::Warn)).collect();
    if problems.is_empty() {
        add(out.said(Mark::Done, &out.strong(&t_in!(tag, "cmd_misc_dc_all_good"))));
    }
    for c in &problems {
        let mark = if c.status == Status::Fail {
            Mark::Failed
        } else {
            Mark::Needs
        };
        add(out.said(mark, &out.strong(&label(tag, c.name))));
        for line in out.wrapped(4, &short_paths(&c.detail)) {
            add(out.dim(&line));
        }
        if let Some(fix) = &c.fix {
            add(out.next(fix, ""));
        }
    }
    let rows: Vec<[String; 2]> = by(Status::Ok)
        .map(|c| {
            [
                format!("{} {}", out.mark(Mark::Done), label(tag, c.name)),
                out.dim(&short_paths(&c.detail)),
            ]
        })
        .collect();
    if !rows.is_empty() {
        add(String::new());
        for line in out.columns(2, &rows) {
            add(line);
        }
    }
    s
}

fn service_state() -> Option<Service> {
    let dir = atlas_host::paths::base();
    let pid = atlas_host::client::live_hostd_pid(&dir);
    let r = atlas_host::service::hostd::report(&dir, &std::env::current_exe().ok()?, pid);
    r.eligible.then(|| Service {
        manager: r.manager.unwrap_or_default(),
        problem: r.problem,
        detail: r.detail.unwrap_or_default(),
        fix: r.fix,
    })
}

impl Facts {
    pub async fn gather() -> Self {
        let install_dir = atlas_core::paths::atlas_home().join("bin");
        let probe = tokio::task::spawn_blocking(terminal_probe).await.ok();
        let (login_path, login_atlas, login_error) = match probe {
            Some(Ok((path, atlas))) => (Some(path), atlas, None),
            Some(Err(e)) => (None, None, Some(e)),
            None => (None, None, Some(Why::ProbeDidNotRun)),
        };
        let app = super::desktop::installed_app()
            .or_else(atlas_core::paths::packaged_app)
            .map(|a| {
                let v = super::desktop::app_version(&a);
                (a, v)
            });
        let gui = !cfg!(target_os = "linux")
            || std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var_os("DISPLAY").is_some();
        let hostd = match tokio::time::timeout(
            std::time::Duration::from_secs(3),
            atlas_host::client::HostClient::connect_dir(&atlas_host::paths::base(), "doctor"),
        )
        .await
        {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(Why::Other(format!("{e:#}"))),
            Err(_) => Err(Why::HostdSilent { secs: 3 }),
        };
        let hostd_runs = hostd.is_ok();
        let service = tokio::task::spawn_blocking(service_state)
            .await
            .ok()
            .flatten();
        Self {
            service,
            care: atlas_host::care::read(&atlas_host::paths::base()),
            // Windows has no keeper by design, which is no fault to report.
            keeper: hostd_runs
                .then(|| {
                    let dir = atlas_host::paths::base();
                    let hostd = atlas_host::client::live_hostd_pid(&dir);
                    atlas_host::service::keeper_report(&dir, hostd)
                })
                .and_then(|k| k.problem)
                .filter(|p| *p != "unsupported"),
            install_dir,
            cli_version: env!("CARGO_PKG_VERSION").into(),
            login_error,
            login_path,
            process_path: std::env::var("PATH").ok(),
            login_atlas,
            app,
            gui,
            hostd,
            stale_skills: super::skills::stale().map_err(|e| Why::Other(format!("{e:#}"))),
            stale_agents: super::setup::outdated(),
            https: if std::env::var("ATLAS_PROXY_TLS").is_ok_and(|v| v.trim() == "0") {
                Https::Off
            } else if atlas_core::proxy::ca_trusted(&atlas_core::proxy::dir()) {
                Https::Trusted
            } else {
                Https::Untrusted
            },
        }
    }
}

/// Start the account's shell the way a terminal emulator does (Linux: interactive, not login;
/// macOS: login, as Terminal.app) and ask it for its `PATH` and which `atlas` it runs. Not
/// `login_env`'s `-l -i` probe: that reads `~/.bash_profile`, which a Linux terminal never does,
/// and would call #265's broken install healthy. Returns `(PATH, atlas or None)`.
fn terminal_probe() -> Result<(String, Option<PathBuf>), Why> {
    if cfg!(windows) {
        // A new terminal there reads the registry's system and user Path, not a shell rc (#340).
        return super::doctor_winpath::terminal_view().ok_or(Why::RegistryUnreadable);
    }
    let (shell, _) = atlas_core::login_env::resolve_shell();
    let name = Path::new(&shell)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let script = match name {
        "nu" => {
            "print $'@@PATH ($env.PATH | str join (char esep))'; print $'@@ATLAS (which atlas | get -o 0.path | default \"\")'"
        }
        "fish" => "echo \"@@PATH \"(string join : $PATH); echo \"@@ATLAS \"(command -v atlas)",
        _ => "echo \"@@PATH $PATH\"; echo \"@@ATLAS $(command -v atlas)\"",
    };
    let flags: &[&str] = if cfg!(target_os = "macos") {
        &["-l", "-i", "-c"]
    } else {
        &["-i", "-c"]
    };
    let mut child = std::process::Command::new(&shell)
        .args(flags)
        .arg(script)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| Why::ShellStart {
            shell: shell.clone(),
            error: e.to_string(),
        })?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    loop {
        if child
            .try_wait()
            .map_err(|e| Why::Other(e.to_string()))?
            .is_some()
        {
            break;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            return Err(Why::ShellSilent {
                shell: shell.clone(),
                secs: 6,
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let out = child
        .wait_with_output()
        .map_err(|e| Why::Other(e.to_string()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |k: &str| {
        text.lines()
            .rev()
            .find_map(|l| l.strip_prefix(k))
            .map(|s| s.trim().to_owned())
    };
    let path = field("@@PATH ").ok_or_else(|| Why::ShellNoPath {
        shell: shell.clone(),
    })?;
    let atlas = field("@@ATLAS ")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    Ok((path, atlas))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `PATH` value in this OS's separator (`:` here, `;` on Windows).
    fn p(dirs: &[&str]) -> String {
        std::env::join_paths(dirs).unwrap().into_string().unwrap()
    }

    fn healthy() -> Facts {
        let dir = PathBuf::from("/home/u/.atlas/bin");
        Facts {
            install_dir: dir.clone(),
            cli_version: "1.5.0".into(),
            login_path: Some(p(&["/home/u/.atlas/bin", "/usr/bin"])),
            login_atlas: Some(dir.join("atlas")),
            process_path: Some(p(&["/home/u/.atlas/bin", "/usr/bin"])),
            app: Some((
                PathBuf::from("/home/u/.local/bin/atlas-desktop"),
                Some("1.5.0".into()),
            )),
            gui: true,
            hostd: Ok(()),
            service: None,
            care: None,
            keeper: None,
            login_error: None,
            https: Https::Trusted,
            stale_skills: Ok(Vec::new()),
            stale_agents: Vec::new(),
        }
    }

    fn get<'a>(c: &'a [Check], name: &str) -> &'a Check {
        c.iter().find(|c| c.name == name).unwrap()
    }

    #[test]
    fn a_healthy_machine_has_no_fix_to_suggest() {
        let c = evaluate(&healthy());
        assert!(
            c.iter().all(|c| c.status == Status::Ok && c.fix.is_none()),
            "{c:#?}"
        );
    }

    /// #265: the installer said "Added to PATH" and a new terminal still said "command not found".
    #[test]
    fn a_new_terminal_without_atlas_fails_and_names_the_installer() {
        let mut f = healthy();
        f.login_path = Some("/usr/bin".into());
        f.login_atlas = None;
        let c = evaluate(&f);
        let t = get(&c, "new terminal");
        assert_eq!(t.status, Status::Fail);
        assert!(t.fix.as_deref().unwrap().contains(if cfg!(windows) {
            "install.ps1"
        } else {
            "install.sh"
        }));
    }

    #[test]
    fn another_atlas_first_on_path_is_named() {
        let mut f = healthy();
        f.login_path = Some(p(&["/usr/bin", "/home/u/.atlas/bin"]));
        f.login_atlas = Some(PathBuf::from("/usr/bin/atlas"));
        let t = evaluate(&f)
            .into_iter()
            .find(|c| c.name == "new terminal")
            .unwrap();
        assert_eq!(t.status, Status::Warn);
        assert!(t.fix.unwrap().contains("/usr/bin/atlas"));
    }

    /// #340, on Windows itself: the registry's `Path` spells the folder with another case and `/`
    /// than `atlas_home()` does, and the installer's copy must still count as this install.
    #[cfg(windows)]
    #[test]
    fn windows_compares_the_installers_copy_without_case_or_slash_direction() {
        let mut f = healthy();
        f.install_dir = PathBuf::from(r"C:\Users\Ana\.atlas\bin");
        f.login_atlas = Some(PathBuf::from("c:/users/ana/.ATLAS/bin/atlas.exe"));
        assert_eq!(get(&evaluate(&f), "new terminal").status, Status::Ok);
        f.login_atlas = Some(PathBuf::from(r"C:\Program Files\Git\cmd\atlas.exe"));
        assert_eq!(get(&evaluate(&f), "new terminal").status, Status::Warn);
        f.login_atlas = None;
        let t = evaluate(&f)
            .into_iter()
            .find(|c| c.name == "new terminal")
            .unwrap();
        assert!(
            t.fix.unwrap().contains("install.ps1"),
            "the fix names the PowerShell installer"
        );
    }

    /// `atlas install` makes the `~/.local/bin/atlas` link on Unix only.
    #[cfg(unix)]
    #[test]
    fn the_local_bin_link_counts_as_this_install() {
        let mut f = healthy();
        f.login_path = Some(p(&["/home/u/.local/bin", "/usr/bin"]));
        f.login_atlas = Some(PathBuf::from("/home/u/.local/bin/atlas"));
        assert_eq!(get(&evaluate(&f), "new terminal").status, Status::Ok);
    }

    #[test]
    fn desktop_missing_on_a_gui_or_out_of_date_suggests_the_command() {
        let mut f = healthy();
        f.app = None;
        assert_eq!(
            get(&evaluate(&f), "desktop app").fix.as_deref(),
            Some("atlas app")
        );
        f.gui = false;
        assert_eq!(get(&evaluate(&f), "desktop app").status, Status::Ok);
        f.app = Some((PathBuf::from("/x"), Some("1.4.0".into())));
        assert_eq!(
            get(&evaluate(&f), "desktop app").fix.as_deref(),
            Some("atlas update")
        );
    }

    #[test]
    fn a_failed_probe_or_silent_hostd_is_a_warning_not_a_failure() {
        let mut f = healthy();
        f.login_path = None;
        f.login_error = Some(Why::Other("timeout".into()));
        f.hostd = Err(Why::Other("connection refused".into()));
        let c = evaluate(&f);
        assert_eq!(get(&c, "new terminal").status, Status::Warn);
        assert_eq!(get(&c, "terminal host").status, Status::Warn);
        assert!(!c.iter().any(|c| c.status == Status::Fail));
    }

    #[test]
    fn the_causes_this_binary_words_are_messages_and_the_systems_text_is_kept() {
        let shell = || "/bin/zsh".to_string();
        for tag in atlas_i18n::locales() {
            for why in [
                Why::RegistryUnreadable,
                Why::ProbeDidNotRun,
                Why::ShellStart {
                    shell: shell(),
                    error: "No such file".into(),
                },
                Why::ShellSilent {
                    shell: shell(),
                    secs: 6,
                },
                Why::ShellNoPath { shell: shell() },
                Why::HostdSilent { secs: 3 },
            ] {
                let text = why.text(tag);
                assert!(!text.starts_with("cmd_misc_"), "{tag}: {why:?} -> {text}");
            }
        }
        assert_eq!(
            Why::Other("connection refused".into()).text("pt-BR"),
            "connection refused"
        );
        assert_eq!(Why::HostdSilent { secs: 3 }.text("en"), "no answer in 3 s");
    }

    #[test]
    fn json_is_english_and_a_check_keeps_its_id_in_every_language() {
        let mut f = healthy();
        f.login_atlas = None;
        let en = evaluate(&f);
        for tag in atlas_i18n::locales() {
            let c = evaluate_in(tag, &f);
            assert_eq!(
                c.iter().map(|c| (c.name, c.status)).collect::<Vec<_>>(),
                en.iter().map(|c| (c.name, c.status)).collect::<Vec<_>>()
            );
            // Every id has a label that is not a missing key.
            for check in &c {
                let l = label(tag, check.name);
                assert!(!l.is_empty() && !l.starts_with("cmd_misc_"), "{tag}: {l}");
            }
        }
        assert_eq!(
            en[0].detail,
            "a new terminal does not find `atlas` (/home/u/.atlas/bin is not on its PATH)"
        );
    }

    // #875: before `atlas dev proxy trust` the proxy's URLs stay http, and doctor names the one command that changes it;
    // a trusted CA and https turned off are both fine.
    #[test]
    fn local_https_names_atlas_proxy_trust_until_the_ca_is_trusted() {
        let mut f = healthy();
        f.https = Https::Untrusted;
        let c = evaluate(&f);
        let h = get(&c, "local https");
        assert_eq!(h.status, Status::Warn);
        assert_eq!(h.fix.as_deref(), Some("atlas dev proxy trust"));
        for ok in [Https::Trusted, Https::Off] {
            f.https = ok;
            let c = evaluate(&f);
            let h = get(&c, "local https");
            assert_eq!((h.status, h.fix.as_deref()), (Status::Ok, None), "{ok:?}");
        }
    }
}
