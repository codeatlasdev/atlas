//! `chat_to_crewmate`: a crewmate that goes on from one chat, with its engine, model, folder, look and instructions,
//! and the conversation as its first memory. The chat stays.

use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::commands::{Answered, carried, chat};
use super::driver::BYPASS;
use super::error::{self, fail};
use crate::crew::store::{CrewmateLook, EngineConfig, ProjectRef};
use crate::server::Hub;

pub(super) struct Request {
    pub name: String,
    pub role: Option<String>,
    pub look: Option<Value>,
    pub group: Option<String>,
}

pub(super) fn make(hub: &Arc<Hub>, conversation: &str, ask: Request, origin: &str) -> Answered {
    if !hub.hosts_crew() {
        return Err(fail(
            error::NO_CREW,
            json!({}),
            "atlas crew --help",
            "crew is off on this computer",
        ));
    }
    let chat = chat(hub, conversation)?;
    let (record, words) = {
        let inner = chat.inner.lock();
        (inner.record.clone(), inner.feed.words())
    };
    // A crewmate runs the model its owner picks: only the engines hostd drives headless do.
    if !atlas_core::agents::get(&record.agent).is_some_and(|a| a.takes_model) {
        return Err(error::unsupported(&record.agent, "become a crewmate"));
    }
    let profile = record
        .profile
        .as_ref()
        .map(|p| p.wire())
        .unwrap_or_default();
    let instructions = profile["instructions"].as_str();
    let role = [ask.role.as_deref(), instructions]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n\n");
    // A look the crew does not draw is left out: a crewmate gets its own.
    let look = ask
        .look
        .or_else(|| profile.get("look").cloned())
        .and_then(|v| serde_json::from_value::<CrewmateLook>(v).ok());
    // Never wider than the chat: what asks there asks here.
    let mode = match record.mode.as_deref() {
        Some(BYPASS) => "bypass",
        Some("acceptEdits") => "edits",
        _ => "ask",
    };
    let engine: EngineConfig =
        serde_json::from_value(json!({"kind": record.agent, "model": record.model}))
            .map_err(|e| error::unsupported(&record.agent, &e.to_string()))?;
    let project = ProjectRef::Path {
        path: record.cwd.to_string_lossy().into_owned(),
    };
    let made = crate::crew::handlers::crewmates::create(
        hub,
        ask.name,
        role,
        record.agent.clone(),
        Some(mode.into()),
        None,
        look,
        Some(engine),
        Some(project),
        None,
        ask.group,
        None,
        origin,
    )?;
    let mut made = made;
    let id = made["id"].as_str().unwrap_or_default().to_string();
    {
        let _update = hub.crew.store.lock_crewmate_update();
        let kept = hub.crew.store.load_crewmate(&id).and_then(|mut c| {
            c.from_chat = Some(conversation.into());
            hub.crew.store.save_crewmate(&c)
        });
        match kept {
            Ok(()) => made["from_chat"] = conversation.into(),
            // i18n-ignore: log
            Err(e) => eprintln!("atlas chat {conversation}: crewmate {id} forgot the chat: {e}"),
        }
    }
    if !words.is_empty() {
        let memory = carried(&words).0;
        if let Err(e) = hub.crew.store.write_memory(&id, &memory) {
            // i18n-ignore: log
            eprintln!("atlas chat {conversation}: crewmate {id} has no memory of it: {e}");
        }
    }
    let name = made["name"].as_str().unwrap_or_default().to_string();
    chat.with(hub, |inner, cx, _| {
        let mut extra = Map::new();
        extra.insert("crewmate".into(), id.clone().into());
        inner.say(
            cx.hub,
            "became_crewmate",
            &[("crewmate", &id), ("name", &name)],
            extra,
        );
    });
    Ok(json!({ "crewmate": made }))
}
