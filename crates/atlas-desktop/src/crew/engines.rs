//! The agent engines on a crew server: check, install and sign in.

use super::*;

// ─── per-agent ship helpers ───────────────────────────────────────────────────

/// Per-agent installation and authentication status on a crew server.
#[derive(Debug, Clone, Serialize)]
pub struct AgentShipStatus {
    pub installed: bool,
    pub signed_in: bool,
}

/// Check whether an agent is installed and signed in on a crew server.
/// `host_key` is the full key, e.g. `"ssh:atlas-crew@136.148.72.141"`.
/// The SSH target is derived by stripping the `"ssh:"` prefix.
#[tauri::command]
pub async fn crew_agent_check(
    host_key: String,
    agent_id: String,
) -> Result<AgentShipStatus, String> {
    ssh_only(&host_key)?;
    let target = server_ssh(&host_key);
    crate::remote::valid_alias(&target.target)?;
    let script =
        check_script(&agent_id).ok_or_else(|| t!("native_crew_unknown_agent", id = &agent_id))?;
    let ssh = tokio::process::Command::new("ssh")
        .no_window()
        .args(target.exec_argv(&script))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    // A check that never answers must not leave the row on "Checking…": give up and say so.
    let out = tokio::time::timeout(std::time::Duration::from_secs(45), ssh)
        .await
        .map_err(|_| {
            t!(
                "native_remote_no_answer",
                target = &target.target,
                seconds = 45
            )
        })?
        .map_err(|e| {
            t!(
                "native_remote_spawn_failed",
                program = "ssh",
                error = e.to_string()
            )
        })?;
    if !out.status.success() && out.stdout.is_empty() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut parts = stdout.trim().splitn(2, '\t');
    let installed = parts.next().unwrap_or("0") == "1";
    let signed_in = parts.next().unwrap_or("0") == "1";
    Ok(AgentShipStatus {
        installed,
        signed_in,
    })
}

/// Install an agent on a crew server, streaming each line as `crew://install-line` event.
/// `host_key` is the full key, e.g. `"ssh:atlas-crew@136.148.72.141"`.
#[tauri::command]
pub async fn crew_agent_install(
    app: AppHandle,
    host_key: String,
    agent_id: String,
) -> Result<(), String> {
    ssh_only(&host_key)?;
    let target = server_ssh(&host_key);
    crate::remote::valid_alias(&target.target)?;
    let script =
        install_script(&agent_id).ok_or_else(|| t!("native_crew_no_installer", id = &agent_id))?;
    let full_cmd = install_command(&script);
    let mut child = tokio::process::Command::new("ssh")
        .no_window()
        .args(target.exec_argv(&full_cmd))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            t!(
                "native_remote_spawn_failed",
                program = "ssh",
                error = e.to_string()
            )
        })?;
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let app2 = app.clone();
    tokio::spawn(pump_install(stdout, app2, false));
    tokio::spawn(pump_install(stderr, app.clone(), true));
    let status = child.wait().await.map_err(|e| {
        t!(
            "native_crew_wait_failed",
            program = "ssh",
            error = e.to_string()
        )
    })?;
    if !status.success() {
        return Err(t!(
            "native_crew_agent_install_failed",
            id = &agent_id,
            code = status.code().unwrap_or(-1)
        ));
    }
    Ok(())
}

/// Shell script that checks install+auth for `agent_id`. Returns tab-separated "0/1\t0/1\n".
fn check_script(agent_id: &str) -> Option<String> {
    let bin = atlas_core::agents::get(agent_id)?.bin.as_str();
    // How each CLI says it is signed in (the same status commands hostd's `engine_login::ENGINES` runs).
    let auth_check = match agent_id {
        "omp" => r#"omp auth export 2>/dev/null | grep -q '"providerType"' && signed_in=1 || true"#,
        "claude" => r#"claude auth status >/dev/null 2>&1 && signed_in=1 || true"#,
        "codex" => r#"codex login status >/dev/null 2>&1 && signed_in=1 || true"#,
        "opencode" => {
            r#"_oc=$(opencode auth list 2>/dev/null); [ -n "$_oc" ] && ! echo "$_oc" | grep -q '0 credentials' && signed_in=1 || true"#
        }
        _ => return None,
    };
    Some(format!(
        concat!(
            // The agents' `PATH` is exported by the ssh helper (`SshTarget::exec_argv`).
            r#"bin=0; command -v {bin} >/dev/null 2>&1 && bin=1; "#,
            r#"signed_in=0; "#,
            r#"if [ "$bin" = "1" ]; then {auth_check}; "#,
            r#"  ef="$HOME/.atlas/agent-env/{id}.env"; "#,
            r#"  [ "$signed_in" = "0" ] && [ -f "$ef" ] && grep -qE '^[A-Z_]+=.' "$ef" 2>/dev/null && signed_in=1 || true; "#,
            r#"fi; "#,
            r#"printf '%s\t%s\n' "$bin" "$signed_in""#
        ),
        bin = bin,
        auth_check = auth_check,
        id = agent_id,
    ))
}

/// The remote command of an agent install: `script` in an interactive-login shell, so `~/.bashrc` and installers
/// that source it work.
fn install_command(script: &str) -> String {
    format!("bash -lc {}", atlas_core::ssh::shq(script))
}

/// The agent's own installer, then `atlas setup <agent> --apply`: without Atlas's hooks the agent never reports
/// "done" to hostd, so every crewmate task sat on "Working" until the 2 h timeout.
fn install_script(agent_id: &str) -> Option<String> {
    let def = atlas_core::agents::get(agent_id)?;
    // A crewmate's omp runs in a pane nobody watches: its first-run wizard ("↑/↓ select · ⏎ confirm") waited
    // for a key forever and the task sat on "Working". Mark the wizard done for atlas-bot only (never on the
    // user's Mac, where the wizard is omp's real onboarding).
    const OMP_WIZARD_DONE: &str = r#"mkdir -p "$HOME/.omp/agent" && f="$HOME/.omp/agent/config.yml" && touch "$f" && chmod 600 "$f" && { grep -q '^setupVersion:' "$f" || echo 'setupVersion: 2' >> "$f"; }"#;
    let (install, setup) = (
        if def.id == "omp" {
            format!("{} && {OMP_WIZARD_DONE}", def.install)
        } else {
            def.install.clone()
        },
        def.setup.as_str(),
    );
    // The installer may have created new dirs: export the agents' PATH again before `atlas setup`.
    Some(format!(
        "{install} && {} && atlas setup {setup} --apply </dev/null",
        atlas_core::ssh::PATH_EXPORT
    ))
}

/// The `ssh -t` argv of an engine's sign-in terminal on crew server `host_key`: its registered port
/// and the agents' `PATH`, the same helper every other ssh call here goes through. The page opens
/// the pty with it, so the sign-in cannot reach a server another way than the check does.
#[tauri::command]
pub fn crew_signin_argv(host_key: String, command: String) -> Result<Vec<String>, String> {
    ssh_only(&host_key)?;
    let t = server_ssh(&host_key);
    crate::remote::valid_alias(&t.target)?;
    Ok(t.terminal_argv(&command))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The engine check, the agent install and the sign-in terminal are one ssh helper: each has the port before
    // the target and the agents' PATH in the remote command (audit #5: sign-in had neither).
    #[test]
    fn check_install_and_signin_share_the_port_and_the_agents_path() {
        let t = atlas_core::ssh::SshTarget::new("atlas-crew@srv", Some(2222));
        let check = t.exec_argv(&check_script("claude").unwrap());
        let install = t.exec_argv(&install_command(&install_script("claude").unwrap()));
        let signin = t.terminal_argv("claude");
        for (what, a) in [
            ("check", &check),
            ("install", &install),
            ("signin", &signin),
        ] {
            let p = a
                .iter()
                .position(|x| x == "-p")
                .unwrap_or_else(|| panic!("{what}: no -p {a:?}"));
            assert_eq!(a[p + 1], "2222", "{what}");
            assert!(
                p < a.iter().position(|x| x == "atlas-crew@srv").unwrap(),
                "{what}"
            );
            let cmd = a.last().unwrap();
            for d in [".local/bin", ".bun/bin", ".npm-global/bin"] {
                assert!(cmd.contains(d), "{what}: {d} missing from {cmd}");
            }
        }
        assert!(signin.contains(&"-t".to_string()));
    }

    #[test]
    fn check_script_covers_all_agents() {
        for id in atlas_core::agents::all().iter().map(|a| a.id.as_str()) {
            let s = check_script(id).unwrap_or_else(|| panic!("{id}: no check script"));
            assert!(s.contains(id), "{id}: missing bin name in script");
            let full = atlas_core::ssh::with_path(&s);
            assert!(full.contains(".bun/bin"), "{id}: missing .bun/bin in PATH");
            assert!(
                full.contains(".local/bin"),
                "{id}: missing .local/bin in PATH"
            );
        }
        assert!(check_script("unknown").is_none());
    }

    // The sign-in argv the page opens its pty with is the helper's, for a registered port, and refuses an
    // address ssh could read as an option.
    #[test]
    fn the_signin_terminal_argv_comes_from_the_registry() {
        let hosts = [CrewServer {
            host: "atlas-crew@srv".into(),
            name: "srv".into(),
            port: Some(2222),
            identity: None,
            admin: None,
            ..Default::default()
        }];
        let t = server_ssh_in(&hosts, "ssh:atlas-crew@srv");
        let a = t.terminal_argv("codex");
        assert_eq!(a[0], "ssh");
        assert!(a.contains(&"-t".to_string()));
        assert!(a.windows(2).any(|w| w[0] == "-p" && w[1] == "2222"));
        assert!(
            server_ssh_in(&hosts, "ssh:-oProxyCommand=x")
                .valid()
                .is_err()
        );
    }

    // Incident: omp installed on a ship without Atlas's hooks never reported "done", so the crewmate's task showed
    // "Working · 62m" until the 2 h timeout. Every engine install must wire the hooks, with the setup name the
    // CLI actually accepts (claude's is `claude-code`), and only after the agent itself installed.
    #[test]
    fn every_engine_install_wires_atlas_hooks_after_installing() {
        for (id, setup) in atlas_core::agents::all()
            .iter()
            .map(|a| (a.id.as_str(), a.setup.as_str()))
        {
            let s = install_script(id).unwrap_or_else(|| panic!("{id}: no installer"));
            let at = s
                .find(&format!("atlas setup {setup} --apply"))
                .unwrap_or_else(|| panic!("{id}: no hooks"));
            assert!(
                s[..at].contains("&&"),
                "{id}: hooks must run only after a successful install"
            );
        }
        assert!(install_script("unknown").is_none());
    }

    // Incident: a fresh omp on the ship stopped at its first-run wizard and every task hung on "Working".
    // Runs the real omp install script (installer stubbed) in a scratch HOME: the wizard must be marked done,
    // once, in a file only atlas-bot can read, keeping anything already in it.
    #[cfg(unix)]
    #[test]
    fn omp_install_marks_the_first_run_wizard_done_once() {
        let home = tempfile::tempdir().unwrap();
        let cfg = home.path().join(".omp/agent/config.yml");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(&cfg, "theme: dark\n").unwrap();
        let script = install_script("omp").unwrap();
        let prep = script
            .split(" && export PATH=")
            .next()
            .unwrap()
            .replace("curl -fsSL https://omp.sh/install | sh", "true");
        for _ in 0..2 {
            let ok = std::process::Command::new("sh")
                .arg("-c")
                .arg(&prep)
                .env("HOME", home.path())
                .status()
                .unwrap()
                .success();
            assert!(ok);
        }
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert_eq!(text, "theme: dark\nsetupVersion: 2\n");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&cfg).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
