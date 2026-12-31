//! The computers of one person in the app (`computers_list` and friends): thin calls on the local hostd, which keeps
//! them (`atlas_host::computers`) as `atlas machine` uses them, and one keeper per computer that keeps a connection
//! to it in the host hub under `computer:<id>`.
//!
//! Events: `computers://changed`, `computers://request {request, name, os, tail}`, `computers://progress {target,
//! step, done, tail}` (`tail`: the end of the asking computer's id, to compare on both screens), and `computers://share_ended {reason}` when
//! the code shown ended by itself (too many wrong tries): share again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};

use crate::host::{HostFail, HostHub, LOCAL};

/// The prefix of a computer's routing key in the host hub and in the project registry.
pub(crate) const PREFIX: &str = "computer:";

pub(crate) fn key(id: &str) -> String {
    format!("{PREFIX}{id}")
}

/// This computer's id, once the local hostd has said it.
static OWN: OnceLock<String> = OnceLock::new();
/// The computers a keeper is keeping.
static KEPT: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// This computer's id.
pub(crate) fn own_id() -> Option<String> {
    OWN.get().cloned()
}

/// Whether the app keeps a connection to the routing key `host`.
pub(crate) fn kept(host: &str) -> bool {
    host.strip_prefix(PREFIX)
        .is_some_and(|id| KEPT.lock().contains(id))
}

/// Whether what asks is a person at this window: not an app an agent started for itself, and not one a script has
/// been driving through the debug bridge. hostd refuses an agent's own connection; the app's connection is the
/// person's, so this is where the app says no.
fn is_person(env: impl Fn(&str) -> Option<String>, home: Option<&Path>, driven: bool) -> bool {
    !driven
        && !atlas_core::agents::inside_agent(env)
        && !home.is_some_and(atlas_core::agents::agent_instance_home)
}

fn driven() -> bool {
    #[cfg(debug_assertions)]
    let driven = crate::debug::driven();
    #[cfg(not(debug_assertions))]
    let driven = false;
    driven
}

/// Refuse the `computer_*` commands that change who reaches what when no person is at the window. Every road from the
/// page goes through here (`host_call` too).
pub(crate) fn guard(cmd: &str) -> Result<(), HostFail> {
    if !cmd.starts_with("computer_") || cmd == "computer_list" {
        return Ok(());
    }
    let env = |k: &str| std::env::var(k).ok();
    if is_person(env, dirs::home_dir().as_deref(), driven()) {
        return Ok(());
    }
    Err(HostFail::coded(
        atlas_host::computers::NEEDS_PERSON,
        json!({}),
        "only a person at this computer may do this",
    ))
}

async fn local(hub: &HostHub, cmd: &str, mut args: Value) -> Result<Value, HostFail> {
    args["host"] = LOCAL.into();
    hub.call_coded(cmd, args).await
}

async fn listed(hub: &HostHub) -> Result<Value, HostFail> {
    let v = local(hub, "computer_list", json!({})).await?;
    if let Some(id) = v["self"]["id"].as_str() {
        let _ = OWN.set(id.to_string());
    }
    Ok(v)
}

#[tauri::command]
pub async fn computers_list(hub: tauri::State<'_, Arc<HostHub>>) -> Result<Value, HostFail> {
    Ok(listed(&hub).await?["computers"].take())
}

#[tauri::command]
pub async fn computer_access(hub: tauri::State<'_, Arc<HostHub>>) -> Result<Value, HostFail> {
    Ok(listed(&hub).await?["access"].take())
}

#[tauri::command]
pub async fn computer_share(hub: tauri::State<'_, Arc<HostHub>>) -> Result<Value, HostFail> {
    local(&hub, "computer_share", json!({})).await
}

#[tauri::command]
pub async fn computer_share_cancel(hub: tauri::State<'_, Arc<HostHub>>) -> Result<(), HostFail> {
    local(&hub, "computer_share_cancel", json!({})).await?;
    Ok(())
}

#[tauri::command]
pub async fn computer_confirm(
    hub: tauri::State<'_, Arc<HostHub>>,
    request: String,
    allow: bool,
) -> Result<(), HostFail> {
    let args = json!({"request": request, "allow": allow});
    local(&hub, "computer_confirm", args).await?;
    Ok(())
}

#[tauri::command]
pub async fn computer_add(
    hub: tauri::State<'_, Arc<HostHub>>,
    target: String,
) -> Result<Value, HostFail> {
    local(&hub, "computer_add", json!({"target": target})).await
}

#[tauri::command]
pub async fn computer_rename(
    hub: tauri::State<'_, Arc<HostHub>>,
    id: String,
    name: String,
) -> Result<(), HostFail> {
    let args = json!({"computer": id, "name": name});
    local(&hub, "computer_rename", args).await?;
    Ok(())
}

#[tauri::command]
pub async fn computer_remove(
    hub: tauri::State<'_, Arc<HostHub>>,
    id: String,
) -> Result<(), HostFail> {
    local(&hub, "computer_remove", json!({"computer": id})).await?;
    Ok(())
}

#[tauri::command]
pub async fn computer_retry(
    app: AppHandle,
    hub: tauri::State<'_, Arc<HostHub>>,
    id: String,
) -> Result<(), HostFail> {
    local(&hub, "computer_retry", json!({"computer": id})).await?;
    reconcile(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn computer_revoke(
    hub: tauri::State<'_, Arc<HostHub>>,
    id: String,
) -> Result<(), HostFail> {
    local(&hub, "computer_revoke", json!({"computer": id})).await?;
    Ok(())
}

/// `folder_list` on the computer `id`.
async fn folders(hub: &HostHub, id: &str, path: Option<&str>) -> Result<Value, HostFail> {
    hub.call_coded("folder_list", json!({"host": key(id), "path": path}))
        .await
}

#[tauri::command]
pub async fn computer_folders(
    hub: tauri::State<'_, Arc<HostHub>>,
    id: String,
    path: Option<String>,
) -> Result<Value, HostFail> {
    Ok(folders(&hub, &id, path.as_deref()).await?["folders"].take())
}

/// Where the public origin of the projects of other computers is kept: their folders are not read from here.
fn origins_file() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".atlas/desktop/computer-origins.json"))
}

fn origins() -> HashMap<String, String> {
    origins_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// The public origin of the project `id` of another computer.
pub(crate) fn origin_of(id: &str) -> Option<String> {
    origins().remove(id)
}

fn keep_origin(id: &str, remote: &str) -> std::io::Result<()> {
    let Some(path) = origins_file() else {
        return Ok(());
    };
    let mut all = origins();
    all.insert(id.to_string(), remote.to_string());
    atlas_host::paths::write_private(&path, serde_json::to_string(&all)?.as_bytes())
}

/// Add the folder `path` of the computer `id` as a project here.
#[tauri::command]
pub async fn projects_add_on(
    app: AppHandle,
    hub: tauri::State<'_, Arc<HostHub>>,
    id: String,
    path: String,
) -> Result<crate::cmds::projects::ProjectView, HostFail> {
    // The other computer says the folder is there, and what its origin is.
    let listing = folders(&hub, &id, Some(&path)).await?;
    let host = key(&id);
    let root = listing["path"]
        .as_str()
        .unwrap_or(&path)
        .trim_end_matches('/')
        .to_string();
    let project = crate::registry::id_for_host(Some(&host), Path::new(&root));
    if let Some(remote) = listing["remote"].as_str()
        && let Err(e) = keep_origin(&project, remote)
    {
        // i18n-ignore: log
        eprintln!("computers: keeping the origin of {root}: {e}");
    }
    let entry = crate::registry::Entry {
        id: project.clone(),
        root,
        pinned: false,
        added: atlas_core::time::utc_rfc3339_now(),
        parent: None,
        port_offset: 0,
        branch: None,
        host: Some(host),
        identity: None,
        project: false,
        order: None,
    };
    let added = entry.clone();
    let fresh = crate::registry::edit(move |entries| {
        if entries.iter().any(|e| e.id == added.id) {
            return Ok(false);
        }
        entries.push(added);
        Ok(true)
    })
    .map_err(HostFail::Text)?;
    if fresh {
        let _ = app.emit("projects://changed", ());
    }
    Ok(crate::cmds::projects::view_of(&entry))
}

/// A push of the local hostd that the app turns into an event of its own.
pub(crate) fn on_push(app: &AppHandle, ev: &Value) {
    let pick = |keys: &[&str]| {
        let mut out = json!({});
        for k in keys {
            out[*k] = ev[*k].clone();
        }
        out
    };
    match ev["ev"].as_str() {
        Some("computers_changed") => {
            let _ = app.emit("computers://changed", ());
            let app = app.clone();
            tauri::async_runtime::spawn(async move { reconcile(&app).await });
        }
        Some("computer_request") => {
            let _ = app.emit(
                "computers://request",
                pick(&["request", "name", "os", "tail"]),
            );
        }
        Some("pairing_ended") if ev["kind"] == "computer" => {
            let _ = app.emit("computers://share_ended", pick(&["reason"]));
        }
        Some("computer_progress") => {
            let _ = app.emit(
                "computers://progress",
                pick(&["target", "step", "done", "tail"]),
            );
        }
        _ => {}
    }
}

/// Start a keeper for every computer this one reaches and has none.
pub(crate) async fn reconcile(app: &AppHandle) {
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    let Ok(v) = listed(&hub).await else { return };
    for c in v["computers"].as_array().into_iter().flatten() {
        let Some(id) = c["id"].as_str() else { continue };
        if c["here"] == true || c["why"] == "removed" || !KEPT.lock().insert(id.to_string()) {
            continue;
        }
        keep(app.clone(), id.to_string());
    }
}

/// Keep a connection to the computer `id` (backoff 2 s to 60 s) while it is listed and lets this one in.
fn keep(app: AppHandle, id: String) {
    tauri::async_runtime::spawn(async move {
        let hub = app.state::<Arc<HostHub>>().inner().clone();
        let host = key(&id);
        let mut backoff = Duration::from_secs(2);
        loop {
            hub.remote_connecting(&host);
            match atlas_host::client::computer(&atlas_host::paths::base(), "desktop", &id).await {
                Ok(c) => {
                    backoff = Duration::from_secs(2);
                    crate::host::serve_client(&app, &host, c).await;
                }
                Err(e) => {
                    hub.set_remote_error(&host, &format!("{e:#}"));
                    let code = e
                        .downcast_ref::<atlas_core::progress::Coded>()
                        .map(|c| c.code);
                    if matches!(
                        code,
                        Some(atlas_host::computers::UNKNOWN | atlas_host::computers::REMOVED)
                    ) {
                        break;
                    }
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(60));
            // Removed while this waited.
            let still = listed(&hub).await.is_ok_and(|v| {
                v["computers"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(|c| c["id"] == id.as_str()))
            });
            if !still {
                break;
            }
        }
        KEPT.lock().remove(&id);
    });
}

/// Start the keepers once the local hostd answers.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // A first run has no computers and a hostd still coming up: `computers_changed` covers what is added later.
        for _ in 0..30 {
            let hub = app.state::<Arc<HostHub>>().inner().clone();
            if hub.client(LOCAL).await.is_ok() {
                reconcile(&app).await;
                return;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_host::computers::{Access, View};

    #[test]
    fn a_window_an_agent_made_or_a_script_drove_is_not_a_person() {
        let none = |_: &str| None;
        let home = Path::new("/Users/m");
        assert!(is_person(none, Some(home), false));
        assert!(!is_person(none, Some(home), true));
        assert!(!is_person(
            |k| (k == "ATLAS_AGENT").then(|| "1".into()),
            Some(home),
            false
        ));
        assert!(!is_person(
            none,
            Some(Path::new("/tmp/atlas-agent-x/home")),
            false
        ));
    }

    /// The app's tests read this file: it is the real serialization of what the commands answer.
    #[test]
    fn computers_fixture_is_the_real_serialization() {
        let computer = |id: &str, name: &str| View {
            id: id.into(),
            name: name.into(),
            here: false,
            os: "linux".into(),
            link: "live",
            route: Some("direct"),
            since: None,
            why: None,
            agents: 0,
            engines: vec!["claude".into(), "omp".into()],
            atlas: "1.6.0".into(),
            ssh: None,
        };
        let computers = vec![
            View {
                here: true,
                os: "macos".into(),
                route: None,
                agents: 2,
                ..computer("aa11", "MacBook do Matheus")
            },
            View {
                ssh: Some("me@box".into()),
                route: Some("ssh"),
                ..computer("bb22", "box")
            },
            View {
                link: "away",
                route: None,
                since: Some(1_798_000_000_000),
                why: Some("unreachable"),
                ..computer("cc33", "studio")
            },
            View {
                link: "update_needed",
                route: None,
                why: Some("outdated"),
                ..computer("dd44", "old")
            },
        ];
        let access = vec![Access {
            id: "bb22".into(),
            name: "box".into(),
            since: 1_798_000_000_000,
            last_seen: 1_798_000_100_000,
        }];
        let repo_key =
            atlas_core::repo::key("https://x-access-token:ghp_SECRET@github.com/Org/Repo.git");
        let entry = crate::registry::Entry {
            id: "p1".into(),
            root: "/home/m/shop".into(),
            pinned: false,
            added: "2026-12-29T00:00:00Z".into(),
            parent: None,
            port_offset: 0,
            branch: None,
            host: Some(key("bb22")),
            identity: None,
            project: false,
            order: None,
        };
        let mut project = serde_json::to_value(crate::cmds::projects::view_of(&entry)).unwrap();
        // Read from a file of this computer in the app; the value is the normalisation's own.
        project["key"] = json!(repo_key);
        project["keys"] = json!([repo_key]);
        assert!(!project.to_string().contains("SECRET"));
        crate::cmds::projects::tests::check_fixture(
            "computers.json",
            &json!({"computers": computers, "access": access, "projects": [project]}),
        );
    }
}
