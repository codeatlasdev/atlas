//! Installing and updating a crew server through the bundled CLI, its output streamed to the page.

use super::*;

#[derive(Debug, Clone, Serialize)]
pub struct CrewInstallLine {
    pub line: String,
    pub is_err: bool,
}

/// argv of `atlas crew install <target> --yes [--sudo-password-stdin] [--port N] [--identity KEY] [--browsers]`. A
/// password is read from stdin by the CLI, never from argv; port 22 is the CLI's default and is left out; the
/// identity is the PATH of a private key file the user picked, never its contents.
pub(super) fn install_argv(
    target: &str,
    port: Option<u16>,
    with_password: bool,
    browsers: bool,
    identity: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = ["crew", "install", target, "--yes"]
        .map(String::from)
        .into();
    if with_password {
        a.push("--sudo-password-stdin".into());
    }
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    if browsers {
        a.push("--browsers".into());
    }
    a
}

/// argv of `atlas crew update <target> [--rollback] [--sudo-password-stdin] [--port N] [--identity KEY]`. No
/// `--version`: the update brings the server to this app's own `atlas`, which is the version the row compares with.
fn update_argv(
    target: &str,
    port: Option<u16>,
    with_password: bool,
    rollback: bool,
    identity: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = ["crew", "update", target].map(String::from).into();
    if rollback {
        a.push("--rollback".into());
    }
    if with_password {
        a.push("--sudo-password-stdin".into());
    }
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    a
}

/// argv of `atlas crew status <target> --json [--port N] [--identity KEY]`.
fn status_argv(target: &str, port: Option<u16>, identity: Option<&str>) -> Vec<String> {
    let mut a = vec!["crew".into(), "status".into(), target.to_string()];
    a.push("--json".into());
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    a
}

/// Whether the report of `atlas crew status --json` says the server runs this app's atlas under unit files of an older
/// one. Only a server at this version is judged: the CLI compares the files with its own text, so for a server behind
/// or ahead a difference means nothing (the version already says what to do).
fn units_stale(report: &serde_json::Value) -> bool {
    report["atlas"]["freshness"] == "current"
        && report["helpers"]
            .as_array()
            .is_some_and(|h| h.iter().any(|h| h["unit_file"] == "stale"))
}

/// Read, over the admin ssh address, whether an update would rewrite unit files of a server that is already at this
/// version. Changes nothing on the server and needs no sudo password (the unit files are world-readable).
#[tauri::command]
pub async fn crew_server_units(
    target: String,
    port: Option<u16>,
    identity: Option<String>,
) -> Result<bool, String> {
    let argv = status_argv(&target, port, identity.as_deref());
    let child = atlas_command(&argv, std::process::Stdio::null())
        .await?
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| t!("native_updates_cannot_run_atlas", error = e.to_string()))?;
    let out = tokio::time::timeout(std::time::Duration::from_secs(60), child.wait_with_output())
        .await
        .map_err(|_| t!("native_remote_no_answer", target = &target, seconds = 60))?
        .map_err(|e| {
            t!(
                "native_crew_wait_failed",
                program = "atlas",
                error = e.to_string()
            )
        })?;
    serde_json::from_slice(&out.stdout)
        .map(|report| units_stale(&report))
        .map_err(|e| e.to_string())
}

/// argv of `atlas crew browsers <verb> <target> [--sudo-password-stdin] [--port N] [--identity KEY]`.
pub(super) fn browsers_argv(
    verb: &str,
    target: &str,
    port: Option<u16>,
    with_password: bool,
    identity: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = ["crew", "browsers", verb, target].map(String::from).into();
    if with_password {
        a.push("--sudo-password-stdin".into());
    }
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    a
}

/// argv of `atlas crew toolchain sync <target> --channel C [--component X]… [--target T]… [--sudo-password-stdin] [--port N]
/// [--identity KEY]`: the names are hostd's (`crew_toolchain_status`), and the CLI checks them again.
fn toolchain_sync_argv(
    target: &str,
    port: Option<u16>,
    with_password: bool,
    identity: Option<&str>,
    channel: &str,
    components: &[String],
    targets: &[String],
) -> Vec<String> {
    let mut a: Vec<String> = ["crew", "toolchain", "sync", target, "--channel", channel]
        .map(String::from)
        .into();
    for c in components {
        a.extend(["--component".into(), c.clone()]);
    }
    for t in targets {
        a.extend(["--target".into(), t.clone()]);
    }
    if with_password {
        a.push("--sudo-password-stdin".into());
    }
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    a
}

fn push_port(a: &mut Vec<String>, port: Option<u16>) {
    if let Some(p) = port.filter(|&p| p != 22) {
        a.extend(["--port".into(), p.to_string()]);
    }
}

fn push_identity(a: &mut Vec<String>, identity: Option<&str>) {
    if let Some(i) = identity.filter(|i| !i.is_empty()) {
        a.extend(["--identity".into(), i.to_string()]);
    }
}

/// The `atlas` child for `argv`, with the user's shell environment and no colour.
pub(super) async fn atlas_command(
    argv: &[String],
    stdin: Stdio,
) -> Result<tokio::process::Command, String> {
    let bin = crate::cmds::atlas_bin()?;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.no_window()
        .envs(crate::shell_env::vars_async().await)
        .env("NO_COLOR", "1")
        .args(argv)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(cmd)
}

/// Run `atlas <argv>`, streaming each output line as `crew://install-line`. When `sudo_password` is given it is
/// piped to the child's stdin (the argv carries `--sudo-password-stdin`), never placed on argv. On failure the
/// error says what kind of failure it was, its last line, and the CLI's own `hint:` when it wrote one.
pub(super) async fn run_streamed(
    app: AppHandle,
    argv: Vec<String>,
    sudo_password: Option<String>,
    what: &str,
) -> Result<(), ConnectError> {
    let stdin = if sudo_password.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut child = atlas_command(&argv, stdin)
        .await
        .map_err(ConnectError::other)?
        .spawn()
        .map_err(|e| {
            ConnectError::other(t!("native_updates_cannot_run_atlas", error = e.to_string()))
        })?;
    // Pipe the sudo password to stdin, then drop it, closing the pipe so the child can proceed.
    if let Some(pw) = sudo_password
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(format!("{pw}\n").as_bytes()).await;
    }
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let (out_lines, err_lines) = tokio::join!(
        pump_install(stdout, app.clone(), false),
        pump_install(stderr, app.clone(), true),
    );
    let st = child.wait().await.map_err(|e| {
        ConnectError::other(t!(
            "native_crew_wait_failed",
            program = "atlas",
            error = e.to_string()
        ))
    })?;
    if st.success() {
        return Ok(());
    }
    let lines = if err_lines.is_empty() {
        out_lines
    } else {
        err_lines
    };
    if lines.is_empty() {
        return Err(ConnectError::other(t!(
            "native_crew_command_failed",
            command = what,
            status = st.to_string()
        )));
    }
    Err(ConnectError::from_lines(&lines))
}

/// Run `atlas crew install <target> --yes`, streaming each output line as
/// `crew://install-line` to the frontend. Returns the error message on failure.
/// When `sudo_password` is provided the install runs with `--sudo-password-stdin`;
/// the password is piped to the child's stdin and never placed on argv. `browsers` adds
/// `--browsers` (the browser for the `capture` tool); `identity` is the private key file
/// the user picked (`--identity`), absent when ssh finds the key by itself.
#[tauri::command]
pub async fn crew_server_install(
    app: AppHandle,
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    browsers: Option<bool>,
    identity: Option<String>,
) -> Result<(), ConnectError> {
    let argv = install_argv(
        &target,
        port,
        sudo_password.is_some(),
        browsers.unwrap_or(false),
        identity.as_deref(),
    );
    run_streamed(app, argv, sudo_password, "atlas crew install").await
}

/// `atlas crew update <target>`, streaming each line as `crew://install-line` like the install. `rollback` restores
/// the binary the last update kept. `target` is the admin address (the account that can `sudo`); the password goes
/// to the CLI's stdin, never argv.
#[tauri::command]
pub async fn crew_server_update(
    app: AppHandle,
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    identity: Option<String>,
    rollback: Option<bool>,
) -> Result<(), ConnectError> {
    let argv = update_argv(
        &target,
        port,
        sudo_password.is_some(),
        rollback.unwrap_or(false),
        identity.as_deref(),
    );
    run_streamed(app, argv, sudo_password, "atlas crew update").await
}

/// `atlas crew toolchain sync <target> --channel …`, streaming each line as `crew://install-line` like the browsers' install.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn crew_toolchain_sync(
    app: AppHandle,
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    identity: Option<String>,
    channel: String,
    components: Vec<String>,
    targets: Vec<String>,
) -> Result<(), String> {
    let argv = toolchain_sync_argv(
        &target,
        port,
        sudo_password.is_some(),
        identity.as_deref(),
        &channel,
        &components,
        &targets,
    );
    run_streamed(app, argv, sudo_password, "atlas crew toolchain sync")
        .await
        .map_err(|e| e.detail)
}

/// Lines of a failed run kept to read its error from: the error and its `caused by:` chain are at the end.
const KEPT_LINES: usize = 80;

/// Emit each line of `rd` as `crew://install-line`; the last [`KEPT_LINES`] non-empty ones are returned.
pub(super) async fn pump_install<R: tokio::io::AsyncRead + Unpin>(
    rd: R,
    app: AppHandle,
    is_err: bool,
) -> Vec<String> {
    let mut lines = BufReader::new(rd).lines();
    let mut kept = std::collections::VecDeque::new();
    while let Ok(Some(l)) = lines.next_line().await {
        let clean = atlas_tui::runtime::text::strip_ansi(&l);
        if !clean.trim().is_empty() {
            if kept.len() == KEPT_LINES {
                kept.pop_front();
            }
            kept.push_back(clean.clone());
        }
        let _ = app.emit(
            "crew://install-line",
            CrewInstallLine {
                line: clean,
                is_err,
            },
        );
    }
    kept.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    // Regression (audit 1.5.0-alpha.32, L5-039): a server at this version under an older unit file failed every task
    // while the desktop said "Up to date". The report is the one the CLI's own test writes.
    #[test]
    fn only_a_server_at_this_version_with_a_stale_unit_needs_the_update() {
        let mut report: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../testdata/crew/crew_status_stale_unit.json"
        ))
        .unwrap();
        assert!(units_stale(&report));
        report["atlas"]["freshness"] = "behind".into();
        assert!(!units_stale(&report));
        report["atlas"]["freshness"] = "current".into();
        report["helpers"][0]["unit_file"] = "current".into();
        assert!(!units_stale(&report));
    }

    // The opt-in must reach the CLI: `--browsers` only when asked, next to `--yes`, with the sudo password
    // flag and the port exactly as before (22 is the CLI's default and stays off argv).
    #[test]
    fn install_passes_browsers_only_when_the_user_opted_in() {
        assert_eq!(
            install_argv("ubuntu@srv", None, false, false, None),
            argv(&["crew", "install", "ubuntu@srv", "--yes"])
        );
        assert_eq!(
            install_argv("ubuntu@srv", Some(22), false, true, None),
            argv(&["crew", "install", "ubuntu@srv", "--yes", "--browsers"])
        );
        assert_eq!(
            install_argv("ubuntu@srv", Some(2222), true, true, None),
            argv(&[
                "crew",
                "install",
                "ubuntu@srv",
                "--yes",
                "--sudo-password-stdin",
                "--port",
                "2222",
                "--browsers"
            ])
        );
    }

    // The desktop's update is the CLI's own `crew update`: the password flag only when one was typed, rollback only
    // when asked, the key by path, port 22 left out.
    #[test]
    fn update_sends_the_flags_the_cli_parses_and_never_a_password() {
        assert_eq!(
            update_argv("ubuntu@srv", None, false, false, None),
            argv(&["crew", "update", "ubuntu@srv"])
        );
        let a = update_argv("ubuntu@srv", Some(2222), true, true, Some("/k/id work"));
        assert_eq!(
            a,
            argv(&[
                "crew",
                "update",
                "ubuntu@srv",
                "--rollback",
                "--sudo-password-stdin",
                "--port",
                "2222",
                "--identity",
                "/k/id work"
            ])
        );
        assert!(
            !update_argv("ubuntu@srv", Some(22), false, false, Some(""))
                .contains(&"--identity".into())
        );
        assert!(
            !update_argv("ubuntu@srv", Some(22), false, false, None).contains(&"--port".into())
        );
    }

    // What the toolchain row sends is a command the CLI parses: every name of the pin is its own flag, the password
    // goes through stdin, never argv.
    #[test]
    fn toolchain_sync_names_every_part_of_the_pin_and_keeps_the_password_off_argv() {
        let a = toolchain_sync_argv(
            "ubuntu@srv",
            Some(2222),
            true,
            Some("/k/id"),
            "1.100.0",
            &["rustfmt".into(), "clippy".into()],
            &["aarch64-apple-darwin".into()],
        );
        assert_eq!(
            a,
            argv(&[
                "crew",
                "toolchain",
                "sync",
                "ubuntu@srv",
                "--channel",
                "1.100.0",
                "--component",
                "rustfmt",
                "--component",
                "clippy",
                "--target",
                "aarch64-apple-darwin",
                "--sudo-password-stdin",
                "--port",
                "2222",
                "--identity",
                "/k/id",
            ])
        );
        assert_eq!(
            toolchain_sync_argv("u@h", None, false, None, "stable", &[], &[]),
            argv(&["crew", "toolchain", "sync", "u@h", "--channel", "stable"])
        );
    }

    #[test]
    fn browsers_commands_target_the_admin_ssh_address_with_port_and_password_flags() {
        assert_eq!(
            browsers_argv("status", "ubuntu@srv", None, false, None),
            argv(&["crew", "browsers", "status", "ubuntu@srv"])
        );
        assert_eq!(
            browsers_argv("install", "ubuntu@srv", Some(2222), true, None),
            argv(&[
                "crew",
                "browsers",
                "install",
                "ubuntu@srv",
                "--sudo-password-stdin",
                "--port",
                "2222"
            ])
        );
        // The password is never an argument.
        let a = browsers_argv("install", "ubuntu@srv", None, true, None);
        assert!(a.iter().all(|s| !s.contains("secret")));
    }
}
