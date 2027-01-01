//! Every failure of a chat has a code, a cause and the next thing to do (`args.next`).

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use atlas_core::progress::Failure;

pub(crate) const UNKNOWN_ENGINE: &str = "chat.unknown_engine";
pub(crate) const ENGINE_MISSING: &str = "chat.engine_missing";
pub(crate) const UNKNOWN: &str = "chat.unknown_conversation";
pub(crate) const BAD_FOLDER: &str = "chat.bad_folder";
pub(crate) const BAD_SESSION: &str = "chat.bad_session";
pub(crate) const IN_TERMINAL: &str = "chat.session_in_terminal";
pub(crate) const RELEASED: &str = "chat.released";
pub(crate) const BUSY: &str = "chat.busy";
pub(crate) const RELEASE_CANCELLED: &str = "chat.release_cancelled";
pub(crate) const UNSUPPORTED: &str = "chat.unsupported";
pub(crate) const ASK_GONE: &str = "chat.ask_gone";
pub(crate) const NOT_QUEUED: &str = "chat.not_queued";
pub(crate) const HELPER_GONE: &str = "chat.helper_gone";
pub(crate) const EMPTY: &str = "chat.empty_message";
pub(crate) const STORE: &str = "chat.store_failed";
pub(crate) const RECORD_NEWER: &str = "chat.record_newer";
pub(crate) const RECORD_UNREADABLE: &str = "chat.record_unreadable";
pub(crate) const TOO_MANY: &str = "chat.too_many";
pub(crate) const PICTURE_GONE: &str = "chat.picture_gone";
pub(crate) const UPGRADING: &str = "chat.upgrading";
pub(crate) const MODELS_FAILED: &str = "chat.models_failed";
pub(crate) const FORBIDDEN: &str = "chat.forbidden";
pub(crate) const BAD_ANSWER: &str = "chat.bad_answer";
pub(crate) const BAD_UPLOAD: &str = "chat.bad_upload";
pub(crate) const BAD_PROFILE: &str = "chat.bad_profile";
pub(crate) const BAD_FILE: &str = "chat.bad_file";
pub(crate) const HELPER_LIMIT: &str = "chat.helper_limit";
pub(crate) const NO_CREW: &str = "chat.crew_off";
pub(crate) const NOT_TRUSTED: &str = "chat.folder_not_trusted";

pub(crate) fn fail(code: &'static str, args: Value, next: &str, why: impl Into<String>) -> Failure {
    Failure::from(coded(code, args, next, why))
}

pub(crate) fn coded(code: &'static str, args: Value, next: &str, why: impl Into<String>) -> Coded {
    let mut args = match args {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    args.insert("next".into(), json!(next));
    Coded::new(code, Value::Object(args), why)
}

pub(crate) fn unknown(conversation: &str) -> Failure {
    fail(
        UNKNOWN,
        json!({ "conversation": conversation }),
        "atlas chat list",
        "there is no such chat",
    )
}

/// Nothing was written, so nothing was sent.
pub(crate) fn store(conversation: &str) -> Failure {
    fail(
        STORE,
        json!({ "conversation": conversation }),
        "atlas doctor",
        "cannot write the chat's record: nothing was sent (is the disk full?)",
    )
}

pub(crate) fn unsupported(agent: &str, what: &str) -> Failure {
    fail(
        UNSUPPORTED,
        json!({ "agent": agent, "what": what }),
        "atlas chat models",
        format!("{agent} cannot {what} in a chat"),
    )
}

pub(crate) fn helper_gone(conversation: &str) -> Failure {
    fail(
        HELPER_GONE,
        json!({ "conversation": conversation }),
        &format!("atlas chat send {conversation} <text>"),
        "that helper is not running: ask the main agent to pass it on",
    )
}

pub(crate) fn missing(agent: &str, why: &str) -> Failure {
    let install = atlas_core::agents::get(agent)
        .map(|a| a.install.as_str())
        .or_else(|| {
            let acp = atlas_core::agents::acp_all().iter();
            acp.filter(|a| a.id == agent)
                .map(|a| a.install.as_str())
                .next()
        })
        .unwrap_or_default();
    fail(ENGINE_MISSING, json!({ "agent": agent }), install, why)
}

/// One failure of each code, for the desktop's catalog test (`protocol::REPLY_CODES`).
#[cfg(test)]
pub(crate) fn samples() -> Vec<Coded> {
    [
        UNKNOWN_ENGINE,
        ENGINE_MISSING,
        UNKNOWN,
        BAD_FOLDER,
        BAD_SESSION,
        IN_TERMINAL,
        RELEASED,
        BUSY,
        RELEASE_CANCELLED,
        UNSUPPORTED,
        ASK_GONE,
        NOT_QUEUED,
        HELPER_GONE,
        EMPTY,
        STORE,
        FORBIDDEN,
        NOT_TRUSTED,
        RECORD_NEWER,
        RECORD_UNREADABLE,
        TOO_MANY,
        PICTURE_GONE,
        UPGRADING,
        BAD_ANSWER,
        BAD_UPLOAD,
        BAD_PROFILE,
        BAD_FILE,
        HELPER_LIMIT,
        NO_CREW,
    ]
    .map(|code| {
        let args = json!({"agent": "codex", "root": "/work/shop"});
        coded(code, args, "atlas chat list", "a chat failed")
    })
    .into()
}
