//! The name, look and instructions a person gives one agent (`chat_profile`), whatever engine it runs. The name is the
//! directory's; the instructions are told to the engine with the next message after they change, and again to a new
//! engine or a new session.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::commands::{Answered, chat};
use super::error::{self, fail};
use super::overview;
use super::record::Record;
use crate::server::Hub;

const NAME_MAX: usize = 40;
const LOOK_MAX: usize = 2048;
const INSTRUCTIONS_MAX: usize = 8 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Profile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// What the engine's session took last: the hash of the instructions and of the engine that took them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    told: Option<String>,
    /// The hash of the instructions that went with the message the engine has not taken yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    telling: Option<String>,
}

impl Profile {
    /// As clients see it.
    pub(crate) fn wire(&self) -> Value {
        let mut v = json!({});
        if let Some(name) = &self.name {
            v["name"] = name.clone().into();
        }
        if let Some(look) = &self.look {
            v["look"] = look.clone();
        }
        if let Some(text) = &self.instructions {
            v["instructions"] = text.clone().into();
        }
        v
    }

    fn empty(&self) -> bool {
        *self == Self::default()
    }
}

fn hash(text: &str) -> String {
    hex::encode(&Sha256::digest(text.as_bytes())[..8])
}

/// Who the engine that has the words is: another engine or another session has not been told.
fn taker(record: &Record, words: &str) -> String {
    let session = record.session_id.as_deref().unwrap_or_default();
    format!("{}:{session}:{words}", record.agent)
}

/// What goes with the next message, if the engine of `record` does not have it yet.
pub(super) fn tell(record: &mut Record) -> Option<String> {
    let mut profile = record.profile.take()?;
    let words = profile.instructions.as_deref().unwrap_or_default();
    let digest = hash(words);
    let had = profile.told.as_deref();
    let note = if had == Some(taker(record, &digest).as_str())
        || (words.is_empty() && had.is_none())
    {
        None
    } else if words.is_empty() {
        Some("The person removed the instructions they had given you in this chat.".to_string())
    } else {
        Some(format!(
            "The person's instructions for you in this chat (they replace any given before):\n{words}"
        ))
    };
    profile.telling = note.is_some().then_some(digest);
    record.profile = (!profile.empty()).then_some(profile);
    note
}

/// The engine took the message.
pub(super) fn taken(record: &mut Record) {
    let Some(mut profile) = record.profile.take() else {
        return;
    };
    if let Some(words) = profile.telling.take() {
        profile.told = Some(taker(record, &words));
    }
    record.profile = Some(profile);
}

fn bad(what: &str, why: &str) -> atlas_core::progress::Failure {
    fail(
        error::BAD_PROFILE,
        json!({ "what": what }),
        "atlas chat list",
        why.to_string(),
    )
}

/// `chat_profile`: an empty string (an empty object for the look) clears.
pub(super) fn set(
    hub: &Arc<Hub>,
    conversation: &str,
    name: Option<String>,
    look: Option<Value>,
    instructions: Option<String>,
) -> Answered {
    let name = name.map(|n| n.trim().to_string());
    if name
        .as_ref()
        .is_some_and(|n| n.chars().count() > NAME_MAX || n.chars().any(char::is_control))
    {
        return Err(bad("name", "a name is one line of at most 40 characters"));
    }
    if look
        .as_ref()
        .is_some_and(|l| !(l.is_object() || l.is_null()) || l.to_string().len() > LOOK_MAX)
    {
        return Err(bad("look", "that look cannot be kept"));
    }
    if instructions
        .as_ref()
        .is_some_and(|i| i.len() > INSTRUCTIONS_MAX)
    {
        return Err(bad("instructions", "instructions are at most 8 KB"));
    }
    let renamed = name.clone();
    let chat = chat(hub, conversation)?;
    let (profile, agent, cwd) = chat.with(hub, |inner, cx, _| {
        let before = inner.record.profile.clone();
        let mut profile = before.clone().unwrap_or_default();
        if let Some(name) = name {
            profile.name = (!name.is_empty()).then_some(name);
        }
        if let Some(look) = look {
            let cleared = look.is_null() || look.as_object().is_some_and(|o| o.is_empty());
            profile.look = (!cleared).then_some(look);
        }
        if let Some(text) = instructions {
            profile.instructions = (!text.trim().is_empty()).then_some(text);
        }
        inner.record.profile = (!profile.empty()).then_some(profile.clone());
        if !inner.save(cx.hub) {
            inner.record.profile = before;
            return Err(error::store(&inner.record.conversation));
        }
        Ok((
            profile.wire(),
            inner.record.agent.clone(),
            inner.record.cwd.clone(),
        ))
    })?;
    // Outside the chat's lock: the directory reads chats.
    if renamed.is_some() {
        let shown = profile["name"].as_str();
        let given = crate::mail::rename(
            hub,
            &crate::mail::chat_key(conversation),
            &cwd,
            &agent,
            shown,
        );
        // The row's name is the directory's, which has it only now.
        overview::changed(hub, conversation, "renamed");
        let mut profile = profile;
        if profile.get("name").is_some() {
            profile["name"] = given.into();
            chat.with(hub, |inner, cx, _| {
                if let Some(p) = &mut inner.record.profile {
                    p.name = profile["name"].as_str().map(Into::into);
                    inner.save(cx.hub);
                }
            });
        }
        return Ok(json!({ "profile": profile }));
    }
    Ok(json!({ "profile": profile }))
}
