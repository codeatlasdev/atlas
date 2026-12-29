//! Running a project: start/stop the stack (locally or through hostd for SSH checkouts),
//! per-service control, actions, and the config overview the dashboard renders.

use atlas_core::sys::CommandExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use atlas_tui::{control, runner};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use super::services::{answers_http, open_target, service_kind};
use super::setup::setup_info;
use super::{load_for, notify_changed, root_of};
use crate::host::HostHub;

fn host_hub(app: &AppHandle) -> std::sync::Arc<HostHub> {
    app.state::<std::sync::Arc<HostHub>>().inner().clone()
}

/// Once per launch, before the first use of any CLI: the CLI inside this app installs itself at `~/.atlas/bin`
/// when none is installed, and replaces an older one there (an app updated by dragging in a new copy must not
/// keep driving the old CLI and its hostd). It never touches a newer one, a dev link or `PATH`
/// (`atlas install --upgrade --seed`). On a failure the app still runs the CLI it carries.
fn seed_cli() {
    use atlas_core::sys::CommandExt as _;
    let overridden = std::env::var_os("ATLAS_BIN").is_some_and(|v| !v.is_empty());
    let Some(cli) = atlas_core::paths::bundled_cli().filter(|_| !overridden) else {
        return;
    };
    let out = std::process::Command::new(&cli)
        .args(["install", "--upgrade", "--seed", "--json"])
        .env("PATH", atlas_core::login_env::path_var())
        .stdin(std::process::Stdio::null())
        .no_window()
        .output();
    match out {
        Ok(o) if o.status.success() => {}
        Ok(o) => crate::diag::incident("cli-install", String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => crate::diag::incident("cli-install", &e.to_string()),
    }
}

/// The CLI the app runs: `$ATLAS_BIN`, `~/.atlas/bin/atlas`, `atlas` on the login shell's and the process `PATH`,
/// then the bundled one. The same lookup hostd's startup uses ([`atlas_host::client::atlas_bin_with`]), so stacks and
/// terminals can never disagree about which CLI exists.
pub(crate) fn atlas_bin() -> Result<PathBuf, String> {
    atlas_bin_checked().map_err(|e| e.to_string())
}

/// [`atlas_bin`] with the typed error (`hostd.cli_not_found`): the terminal host's connect loop reports it with its code.
pub(crate) fn atlas_bin_checked() -> Result<PathBuf, atlas_host::client::CallError> {
    static SEEDED: std::sync::Once = std::sync::Once::new();
    SEEDED.call_once(seed_cli);
    let login = atlas_core::login_env::path_var();
    atlas_host::client::atlas_bin_with(Some(login.as_os_str()).filter(|p| !p.is_empty()))
}

#[tauri::command]
pub async fn stack_start(
    app: AppHandle,
    id: String,
    services: Vec<String>,
    profiles: Vec<String>,
) -> Result<(), String> {
    let e = super::find(&id)?;
    let root = PathBuf::from(&e.root);
    if e.is_remote() {
        let mut argv = vec![
            "env".to_string(),
            format!("{}={}", atlas_config::PORT_OFFSET_ENV, e.port_offset),
        ];
        argv.extend(["atlas", "dev", "--detach", "--dir", &e.root].map(String::from));
        argv.extend(services);
        for p in profiles {
            argv.extend(["--profile".into(), p]);
        }
        let hub = host_hub(&app);
        let r = hub
            .call(
                "exec",
                json!({"host": e.host(), "cwd": e.root, "argv": argv, "timeout_ms": 120_000}),
            )
            .await?;
        notify_changed(&app);
        return if r["code"] == 0 {
            Ok(())
        } else {
            Err("atlas dev --detach failed on the host".into())
        };
    }
    let mut cmd = tokio::process::Command::new(atlas_bin()?);
    cmd.no_window();
    cmd.envs(crate::shell_env::vars_async().await);
    if e.port_offset > 0 {
        cmd.env(atlas_config::PORT_OFFSET_ENV, e.port_offset.to_string());
    }
    cmd.args(["dev", "--detach", "--dir"])
        .arg(&root)
        .args(&services);
    for p in &profiles {
        cmd.args(["--profile", p]);
    }
    let out = cmd
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("cannot run atlas: {e}"))?;
    notify_changed(&app);
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("atlas dev --detach failed ({})", out.status)
        } else {
            err
        })
    }
}

#[tauri::command]
pub async fn stack_stop(app: AppHandle, id: String) -> Result<(), String> {
    let e = super::find(&id)?;
    if e.is_remote() {
        let hub = host_hub(&app);
        hub.call(
            "exec",
            json!({"host": e.host(), "cwd": e.root, "argv": ["atlas", "down", "--dir", e.root], "timeout_ms": 30_000}),
        )
        .await?;
        notify_changed(&app);
        return Ok(());
    }
    let root = root_of(&id)?;
    let res = runner::down(&root, Duration::from_secs(10)).await?;
    notify_changed(&app);
    match res {
        runner::DownOutcome::Timeout { pid } => Err(format!("atlas (pid {pid}) is still stopping")),
        _ => Ok(()),
    }
}

async fn call(root: &Path, cmd: &str, args: Value) -> Result<Value, String> {
    let resp = control::call(root, cmd, args).await?;
    if resp.ok {
        Ok(resp.data.unwrap_or(Value::Null))
    } else {
        Err(resp.error.unwrap_or_else(|| format!("{cmd} failed")))
    }
}

#[tauri::command]
pub async fn service_cmd(id: String, cmd: String, service: String) -> Result<Value, String> {
    if !matches!(
        cmd.as_str(),
        "start_service" | "stop_service" | "restart_service"
    ) {
        return Err(format!("unknown service command {cmd}"));
    }
    call(&root_of(&id)?, &cmd, json!({ "service": service })).await
}

/// `{ needs_confirm: text }` when the action has a `confirm:` gate and `confirmed` is false.
#[tauri::command]
pub async fn action_run(id: String, target: String, confirmed: bool) -> Result<Value, String> {
    let root = root_of(&id)?;
    if !confirmed
        && let Ok((cfg, _)) = atlas_config::load_or_detect(&root)
        && let Some(a) = cfg
            .actions
            .iter()
            .find(|a| a.label == target || a.key.to_string() == target)
        && let Some(text) = a.confirm.as_deref().filter(|c| !c.is_empty())
    {
        return Ok(json!({ "needs_confirm": text, "label": a.label }));
    }
    call(
        &root,
        "run_action",
        json!({ "action": target, "confirmed": confirmed }),
    )
    .await
}

/// The `services` rows of [`project_config`].
fn service_rows(cfg: &atlas_config::ProjectConfig) -> Vec<Value> {
    let scope = cfg.address_scope();
    let mut services: Vec<Value> = cfg
        .services
        .iter()
        .map(|(n, s)| {
            let kind = service_kind(n, s);
            json!({
                "name": n, "port": s.port, "enabled": s.is_enabled(),
                // Where it answers (#880), as `atlas_config` says: the proxy URL while served, else localhost:<port>.
                "hostname": scope.hostname(n), "url": scope.address(n, s.port).url,
                "kind": kind, "open_key": s.open_key.map(|k| k.to_string()),
                "target": open_target(kind, s),
                // Whether "open in the browser" is offered at all.
                "http": answers_http(s),
                "command": s.command, "dir": s.dir,
                "depends_on": s.deps().into_iter().map(|(d, _)| d).collect::<Vec<_>>(),
            })
        })
        .collect();
    services.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    services
}

/// Services (with ports) and actions from the config, for the overview.
#[tauri::command]
pub fn project_config(id: String) -> Result<Value, String> {
    let (root, cfg) = load_for(&id)?;
    let services = service_rows(&cfg);
    let actions: Vec<Value> = cfg
        .actions
        .iter()
        .map(|a| {
            json!({
                "key": a.key.to_string(), "label": a.label, "group": a.group,
                "confirm": a.confirm, "session": a.session || a.platform.is_some(),
            })
        })
        .collect();
    Ok(
        json!({ "name": cfg.name, "services": services, "actions": actions, "setup": setup_info(&root, &cfg), "detected": detected_label(&root) }),
    )
}

/// What Atlas recognised in a folder (`Rust project (Cargo.toml)`), for the panel when it has no services to show.
/// `None` with an `atlas.yaml` (the file is the source of truth, whatever else the folder holds) or when nothing is
/// recognised.
fn detected_label(root: &Path) -> Option<String> {
    if root.join("atlas.yaml").is_file() {
        return None;
    }
    let d = atlas_core::domain::project::detect_project(root);
    atlas_core::domain::project::detection_label(root, &d)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Contract: `lib/api.ts` `ProjectConfig.detected` is this string or null; the panel's empty state names it.
    #[test]
    fn detected_label_names_the_stack_only_when_there_is_no_atlas_yaml() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
        assert_eq!(
            detected_label(t.path()).as_deref(),
            Some("Rust project (Cargo.toml)")
        );
        std::fs::write(t.path().join("atlas.yaml"), "name: x\nservices: {}\n").unwrap();
        assert_eq!(detected_label(t.path()), None);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(detected_label(empty.path()), None);
    }

    // Contract: `apps/desktop/src/lib/__fixtures__/project-config-services.json` is what `project_config` really sends
    // for a project the detector recognised and for a written atlas.yaml; `panelState.test.ts` renders it.
    // `UPDATE_FIXTURES=1` regenerates it. The addresses are left out and the
    // detected port is fixed: they depend on the folder, not on the rule.
    #[test]
    fn project_config_service_rows_fixture_is_the_real_output() {
        let dir = tempfile::tempdir().unwrap();
        let rows = |name: &str, file: &str, text: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir(&root).unwrap();
            std::fs::write(root.join(file), text).unwrap();
            let (cfg, _) =
                atlas_config::load_or_detect_in(&root, atlas_core::lang::DEFAULT).unwrap();
            let mut rows = service_rows(&cfg);
            for row in &mut rows {
                let row = row.as_object_mut().unwrap();
                row.remove("url");
                row.remove("hostname");
                // A port Atlas picked itself follows the folder's path, which is a temporary one here.
                if row["command"] == "vite" {
                    row.insert("port".into(), 4321.into());
                    row["target"]["url"] = "http://localhost:4321".into();
                }
            }
            rows
        };
        let fresh = json!({
            "detected": rows("shop", "package.json", r#"{ "name": "shop", "scripts": { "dev": "vite" } }"#),
            "written": rows("written", "atlas.yaml", concat!(
                "name: written\nservices:\n",
                "  site: { command: x, port: 3000 }\n",
                "  zed: { command: x, port: 3001, health: 'http://localhost:3001/up' }\n",
                "  sessions: { command: x, port: 6379 }\n",
                "  store: { command: x, port: 5432 }\n",
            )),
        });
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/src/lib/__fixtures__/project-config-services.json");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            // Tab-indented, as `bun fmt --check src` wants the committed file.
            let mut buf = Vec::new();
            let mut ser = serde_json::Serializer::with_formatter(
                &mut buf,
                serde_json::ser::PrettyFormatter::with_indent(b"\t"),
            );
            serde::Serialize::serialize(&fresh, &mut ser).unwrap();
            std::fs::write(&path, String::from_utf8(buf).unwrap() + "\n").unwrap();
        }
        let committed: Value = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it"),
        )
        .unwrap();
        assert_eq!(
            committed, fresh,
            "stale fixture: re-run with UPDATE_FIXTURES=1"
        );
    }
}
