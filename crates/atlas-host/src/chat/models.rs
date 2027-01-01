//! The models of each engine, from the engine installed here: asked without a turn, cached with their age in
//! `<hostd dir>/chat/models.json`, and pushed (`chat_models`) as each engine answers. No model name is typed in this
//! code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::adapter::{self, AdapterRef};
use super::driver::{MANUAL, Out, Outs};
use super::engine::{Engine, News};
use super::menu::CommandInfo;
use super::session::Bins;
use super::{error, feed, record};
use crate::protocol::PUSH_CHAT;
use crate::server::Hub;

/// How long the rest of its answers have once its models came.
const LAST: Duration = Duration::from_secs(3);
/// How long what an engine said for a folder is taken as it is: its settings are files a person edits.
const FRESH_MS: u64 = 15_000;
/// The most answers for folders that are remembered.
const FOLDERS_MAX: usize = 64;

/// How long an engine has to say its models.
const PROBE: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 30 });

fn cache_file(hostd: &Path) -> std::path::PathBuf {
    record::root(hostd).join("models.json")
}

fn cached(hostd: &Path) -> BTreeMap<String, Value> {
    std::fs::read(cache_file(hostd))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The commands `agent` said when it was last asked, outside any project.
pub(crate) fn commands(hostd: &Path, agent: &str) -> Vec<CommandInfo> {
    let said = cached(hostd)
        .remove(agent)
        .map(|mut c| c["commands"].take());
    said.and_then(|list| serde_json::from_value(list).ok())
        .unwrap_or_default()
}

/// A probe: the hostd dir, the agent, and the folder a chat would work in (none: hostd's own, empty one).
type Asked = (PathBuf, String, Option<PathBuf>);

/// The probes that run; held while the cache is changed.
static PROBING: Mutex<BTreeSet<Asked>> = Mutex::new(BTreeSet::new());

/// What the engines said for a folder, as [`probe`] gives it.
static HERE: Mutex<BTreeMap<Asked, Value>> = Mutex::new(BTreeMap::new());

fn here(hub: &Hub, agent: &str, cwd: &Path) -> Option<Value> {
    let key = (hub.dir.clone(), agent.to_string(), Some(cwd.to_path_buf()));
    HERE.lock().get(&key).cloned()
}

/// What the chat `view` runs until somebody chooses: what its engine said for its folder, else for no folder.
pub(super) fn fill(hub: &Hub, view: &mut Value) {
    let agent = view["agent"].as_str().unwrap_or_default();
    let cwd = Path::new(view["cwd"].as_str().unwrap_or_default());
    let said = here(hub, agent, cwd).or_else(|| cached(&hub.dir).remove(agent));
    let Some(said) = said else { return };
    let own = &said["default"];
    let options = &mut view["options"];
    // A client that asks for no list (the phone) offers them before the engine runs.
    for key in ["models", "efforts"] {
        if options[key].as_array().is_none_or(Vec::is_empty) && said[key].is_array() {
            options[key] = said[key].clone();
        }
    }
    let chosen = !options["model"].is_null();
    for key in ["model", "effort", "mode"] {
        if options[key].is_null() && !own[key].is_null() && !(chosen && key == "effort") {
            options[key] = own[key].clone();
        }
    }
}

fn store(hostd: &Path, agent: &str, value: &Value) {
    let mut all = cached(hostd);
    all.insert(agent.into(), value.clone());
    if let Ok(data) = serde_json::to_vec(&all) {
        let _ = atlas_core::fs::write_atomic(
            &cache_file(hostd),
            &data,
            atlas_core::fs::Mode::OwnerOnly,
        );
    }
}

/// The lists as they are cached, at once. An engine that is asked (again) answers in its own time, as `chat_models`.
/// With `cwd`, what each engine says there: it is asked in that folder once the person trusts what it would load.
pub(crate) fn list(hub: &Arc<Hub>, refresh: bool, cwd: Option<&Path>, bins: &Bins) -> Value {
    let mut cache = cached(&hub.dir);
    let now = feed::now().as_millis() as u64;
    for adapter in adapter::ALL.iter() {
        let agent = adapter.agent();
        match bins(agent) {
            Err(why) => {
                let install = atlas_core::agents::get(agent).map(|a| a.install.clone());
                cache.insert(
                    agent.into(),
                    json!({"status": "missing", "why": why, "next": install}),
                );
            }
            Ok(program) => {
                let missing = cache.get(agent).is_none_or(|c| c["status"] == "missing");
                if missing {
                    cache.insert(agent.into(), json!({"status": "loading"}));
                }
                let mut asked = refresh || missing;
                if asked {
                    self::refresh(hub, adapter.clone(), program.clone(), None);
                }
                if let Some(cwd) = cwd {
                    let home = super::commands::home(hub);
                    let trusted =
                        super::trust::list(&hub.dir, &[adapter.as_ref()], cwd, &home).trusted;
                    let said = here(hub, agent, cwd).filter(|_| trusted);
                    let old = |v: &Value| now.saturating_sub(v["fetched_ms"].as_u64().unwrap_or(0));
                    if trusted && (refresh || said.as_ref().is_none_or(|v| old(v) > FRESH_MS)) {
                        self::refresh(hub, adapter.clone(), program, Some(cwd));
                        asked = true;
                    }
                    if let Some(said) = said {
                        cache.insert(agent.into(), said);
                    } else if !trusted && let Some(entry) = cache.get_mut(agent) {
                        entry["untrusted"] = true.into();
                    }
                }
                // A `chat_models` push of this engine is to come.
                if asked && let Some(entry) = cache.get_mut(agent) {
                    entry["refreshing"] = true.into();
                }
            }
        }
    }
    let chats = record::all(&hub.dir);
    for adapter in adapter::ALL.iter() {
        if let Some(entry) = cache.get_mut(adapter.agent()) {
            entry["capabilities"] = json!(adapter.capabilities());
            say_modes(entry, adapter.as_ref(), &chats);
            drop_commands(entry);
        }
    }
    // An ACP agent says its models in a session, and a probe makes none: listed as it is, nothing is started.
    for adapter in adapter::acp(&super::commands::home(hub)) {
        let agent = adapter.agent();
        let entry = match bins(agent) {
            Ok(_) => json!({"status": "ok", "models": [], "capabilities": adapter.capabilities()}),
            Err(why) => {
                let next = atlas_core::agents::acp_all()
                    .iter()
                    .find(|a| a.id == agent)
                    .map(|a| a.install.clone());
                json!({"status": "missing", "why": why, "next": next,
                       "capabilities": adapter.capabilities()})
            }
        };
        cache.insert(agent.into(), entry);
    }
    json!({ "engines": cache })
}

/// The permission modes a new chat of the engine offers (`modes`) and the one it would start in (`mode`, left out when
/// only the engine's own settings say).
fn say_modes(entry: &mut Value, adapter: &dyn adapter::Adapter, chats: &[record::Record]) {
    if !adapter.capabilities().modes {
        return;
    }
    let driver = adapter.driver(PathBuf::new(), None);
    entry["modes"] = json!(super::cards::offered(&driver.options().modes));
    if let Some(mode) = super::opening::starting_mode(chats, adapter.agent()) {
        entry["mode"] = mode.into();
    }
}

/// A hundred of them in a list of models: whoever wants them asks `chat_commands`.
fn drop_commands(engine: &mut Value) {
    if let Some(e) = engine.as_object_mut() {
        e.remove("commands");
    }
}

/// Ask `adapter`'s engine again, unless it is being asked. Its answer is cached and pushed when it comes, whatever the
/// other engines do.
fn refresh(hub: &Arc<Hub>, adapter: AdapterRef, program: PathBuf, cwd: Option<&Path>) {
    let key: Asked = (
        hub.dir.clone(),
        adapter.agent().to_string(),
        cwd.map(Path::to_path_buf),
    );
    if !PROBING.lock().insert(key.clone()) {
        return;
    }
    let hub = hub.clone();
    tokio::spawn(async move {
        let agent = key.1.as_str();
        // A folder of hostd's own, empty: an engine loads nothing of a project (or of the home, as a folder) to say
        // its models.
        let empty = record::root(&hub.dir).join("probe").join(agent);
        let made = match &key.2 {
            Some(_) => Ok(()),
            None => {
                let _ = std::fs::remove_dir_all(&empty);
                std::fs::create_dir_all(&empty)
            }
        };
        let mut value = match made {
            Ok(()) => {
                said(
                    adapter.as_ref(),
                    &program,
                    key.2.as_deref().unwrap_or(&empty),
                )
                .await
            }
            Err(e) => json!({"status": "failed", "why": e.to_string()}),
        };
        // Whatever went wrong, a caller waiting for this engine is told it is over.
        if value["status"] == "failed" {
            value["code"] = error::MODELS_FAILED.into();
        }
        {
            let mut probing = PROBING.lock();
            if key.2.is_some() {
                let mut here = HERE.lock();
                if here.len() >= FOLDERS_MAX {
                    here.clear();
                }
                here.insert(key.clone(), value.clone());
            } else {
                store(&hub.dir, agent, &value);
            }
            probing.remove(&key);
        }
        value["capabilities"] = json!(adapter.capabilities());
        say_modes(&mut value, adapter.as_ref(), &record::all(&hub.dir));
        drop_commands(&mut value);
        let mut line = json!({"ev": "chat_models", "agent": agent, "engine": value});
        if let Some(cwd) = &key.2 {
            line["cwd"] = json!(cwd);
        }
        hub.broadcast_cap(PUSH_CHAT, line.to_string());
    });
}

/// What the engine says of itself. One that prints its list may still be loading it, and prints a part or nothing: it is
/// asked until it says the same twice, and nothing is believed only at the end.
async fn said(adapter: &dyn adapter::Adapter, program: &Path, folder: &Path) -> Value {
    let mut value = probe(adapter, program, folder).await;
    if adapter.listed_models("").is_none() {
        return value;
    }
    for _ in 0..8 {
        if value["status"] == "failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        let next = probe(adapter, program, folder).await;
        let same = next["models"] == value["models"] && next["status"] == "ok";
        value = next;
        if same {
            break;
        }
    }
    value
}

/// What `program` says of itself. `status`: `ok`, `signed_out` or `failed`.
async fn probe(adapter: &dyn adapter::Adapter, program: &Path, folder: &Path) -> Value {
    let (tx, mut news) = mpsc::unbounded_channel();
    let spawned = Engine::spawn(program, &adapter.probe_args(), folder, true, 0, move |n| {
        let _ = tx.send(n);
    });
    let engine = match spawned {
        Ok(engine) => engine,
        Err(e) => return json!({"status": "failed", "why": e.to_string()}),
    };
    let settings = settings(adapter, program, folder);
    let mut driver = adapter.prober(folder.to_path_buf());
    let mut out = Outs::new();
    let mut printed = String::new();
    let listing = adapter.listed_models("").is_some();
    if !listing {
        driver.hello(&mut out);
    }
    let asked = tokio::time::timeout(PROBE, async {
        loop {
            while let Some(next) = out.pop_front() {
                if let Out::Write(frame) = next {
                    engine.write(&frame);
                }
            }
            if driver.told() {
                return Ok(());
            }
            // An older engine may not know the last question: its models are not held back by it.
            let listed = !driver.options().models.is_empty();
            let wait = if listed { LAST } else { PROBE };
            let Ok(next) = tokio::time::timeout(wait, news.recv()).await else {
                return if listed {
                    Ok(())
                } else {
                    Err("it did not answer".into())
                };
            };
            match next {
                Some(News::Line(line)) if listing => printed.push_str(&line),
                Some(News::Line(line)) => {
                    if let Ok(frame) = serde_json::from_str(&line) {
                        driver.line(&frame, &mut out);
                    }
                }
                Some(News::Journaled) => {}
                Some(News::Exit { success: true, .. }) if listing => return Ok(()),
                Some(News::Exit { stderr, .. }) => return Err(stderr),
                None => return Err(String::new()),
            }
        }
    });
    let (answer, settings) = tokio::join!(asked, settings);
    let answer = answer.unwrap_or_else(|_| Err("it did not answer".into()));
    let at = feed::now().as_millis() as u64;
    let value = match answer {
        Err(why) => json!({"status": "failed", "why": why, "fetched_ms": at}),
        Ok(()) => {
            let options = driver.options();
            let mut own = options.clone();
            adapter.read_settings(&settings, &mut own);
            // claude's name for the mode that asks.
            let mode = own
                .mode
                .map(|m| if m == "default" { MANUAL.into() } else { m });
            let models = adapter
                .listed_models(&printed)
                .unwrap_or_else(|| options.models.clone());
            let status = if options.signed_in == Some(false) || models.is_empty() {
                "signed_out"
            } else {
                "ok"
            };
            json!({"status": status, "models": models, "efforts": options.efforts, "commands": options.commands,
                "default": {"model": own.model, "effort": own.effort, "mode": mode}, "fetched_ms": at})
        }
    };
    engine.end(Duration::from_secs(3)).await;
    value
}

/// The settings a prober cannot ask for, as the engine prints them; null where there are none or it does not know how.
async fn settings(adapter: &dyn adapter::Adapter, program: &Path, folder: &Path) -> Value {
    let Some(args) = adapter.settings_args() else {
        return Value::Null;
    };
    let mut cmd = tokio::process::Command::new(program);
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args(args)
        .current_dir(folder)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(PROBE, cmd.output()).await {
        Ok(Ok(out)) => serde_json::from_slice(&out.stdout).unwrap_or_default(),
        _ => Value::Null,
    }
}
