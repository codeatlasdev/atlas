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
use super::driver::{Out, Outs};
use super::engine::{Engine, News};
use super::menu::CommandInfo;
use super::session::Bins;
use super::{error, feed, record};
use crate::protocol::PUSH_CHAT;
use crate::server::Hub;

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

/// The probes that run, by (hostd dir, agent); held while the cache is changed.
static PROBING: Mutex<BTreeSet<(PathBuf, String)>> = Mutex::new(BTreeSet::new());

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
pub(crate) fn list(hub: &Arc<Hub>, refresh: bool, bins: &Bins) -> Value {
    let mut cache = cached(&hub.dir);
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
                if refresh || missing {
                    self::refresh(hub, adapter.clone(), program);
                    // A `chat_models` push of this engine is to come.
                    if let Some(entry) = cache.get_mut(agent) {
                        entry["refreshing"] = true.into();
                    }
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
fn refresh(hub: &Arc<Hub>, adapter: AdapterRef, program: PathBuf) {
    let key = (hub.dir.clone(), adapter.agent().to_string());
    if !PROBING.lock().insert(key.clone()) {
        return;
    }
    let hub = hub.clone();
    tokio::spawn(async move {
        let agent = key.1.as_str();
        // A folder of hostd's own, empty: an engine loads nothing of a project (or of the home, as a folder) to say
        // its models.
        let folder = record::root(&hub.dir).join("probe").join(agent);
        let _ = std::fs::remove_dir_all(&folder);
        let mut value = match std::fs::create_dir_all(&folder) {
            Ok(()) => probe(adapter.as_ref(), &program, &folder).await,
            Err(e) => json!({"status": "failed", "why": e.to_string()}),
        };
        // Whatever went wrong, a caller waiting for this engine is told it is over.
        if value["status"] == "failed" {
            value["code"] = error::MODELS_FAILED.into();
        }
        {
            let mut probing = PROBING.lock();
            store(&hub.dir, agent, &value);
            probing.remove(&key);
        }
        value["capabilities"] = json!(adapter.capabilities());
        say_modes(&mut value, adapter.as_ref(), &record::all(&hub.dir));
        drop_commands(&mut value);
        let line = json!({"ev": "chat_models", "agent": agent, "engine": value});
        hub.broadcast_cap(PUSH_CHAT, line.to_string());
    });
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
    let mut driver = adapter.driver(folder.to_path_buf(), None);
    let mut out = Outs::new();
    let mut printed = String::new();
    let listing = adapter.listed_models("").is_some();
    if !listing {
        driver.hello(&mut out);
    }
    let answer = tokio::time::timeout(PROBE, async {
        loop {
            while let Some(next) = out.pop_front() {
                match next {
                    Out::Write(frame) => engine.write(&frame),
                    Out::Options if !driver.options().models.is_empty() => return Ok(()),
                    _ => {}
                }
            }
            match news.recv().await {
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
    })
    .await
    .unwrap_or_else(|_| Err("it did not answer".into()));
    let at = feed::now().as_millis() as u64;
    let value = match answer {
        Err(why) => json!({"status": "failed", "why": why, "fetched_ms": at}),
        Ok(()) => {
            let options = driver.options();
            let models = adapter
                .listed_models(&printed)
                .unwrap_or_else(|| options.models.clone());
            let status = if options.signed_in == Some(false) || models.is_empty() {
                "signed_out"
            } else {
                "ok"
            };
            json!({"status": status, "models": models, "efforts": options.efforts, "commands": options.commands, "fetched_ms": at})
        }
    };
    engine.end(Duration::from_secs(3)).await;
    value
}
