//! What a phone may do with the project chats (`chat_*`), and what it is shown of them without `approve`.

use serde_json::{Value, json};

use super::Scope;
use crate::chat::Cmd;
use crate::server::Hub;

/// The scope a `chat_*` command needs; `Err`: never from a phone. An answer is `approve` here and `act` when it answers
/// a question ([`scope_here`]).
pub(super) fn scope(cmd: &Cmd) -> Result<Scope, &'static str> {
    use Cmd as C;
    Ok(match cmd {
        C::ChatList { .. }
        | C::ChatSessions { .. }
        | C::ChatCommands { .. }
        | C::ChatModels { .. }
        | C::ChatSince { .. }
        | C::ChatPicture { .. }
        | C::ChatTrust { dry_run: true, .. }
        | C::ChatSwitch { dry_run: true, .. }
        | C::ChatOptions {
            model: None,
            effort: None,
            mode: None,
            ..
        } => Scope::Read,
        // A folder is named by registry ids only.
        C::ChatOpen { cwd: Some(_), .. } => return Err("cwd"),
        C::ChatOpen {
            conversation: Some(_),
            peek: true,
            ..
        } => Scope::Read,
        C::ChatOpen { mode: Some(_), .. } => Scope::Approve,
        C::ChatOpen { .. }
        | C::ChatSend { .. }
        | C::ChatSteer { .. }
        | C::ChatTell { .. }
        | C::ChatQueue { .. }
        | C::ChatStop { .. }
        | C::ChatAside { .. }
        | C::ChatAsideStop { .. }
        | C::ChatDraft { .. }
        | C::ChatSwitch { .. }
        | C::ChatPicturePut { .. }
        | C::ChatFilePut { .. }
        | C::ChatProfile { .. }
        | C::ChatToCrewmate { .. }
        | C::ChatOptions { mode: None, .. } => Scope::Act,
        C::ChatOptions { .. } | C::ChatAnswer { .. } => Scope::Approve,
        // Trusting a folder, raw frames, deleting, handing a session to a terminal and starting a helper are done at
        // the computer.
        C::ChatTrust { .. }
        | C::ChatDebug { .. }
        | C::ChatClose { .. }
        | C::ChatSuspend { .. }
        | C::ChatRelease { .. }
        | C::ChatDelegate { .. } => return Err("phone"),
    })
}

/// [`scope`], knowing what the chat holds.
pub(super) fn scope_here(hub: &Hub, cmd: &Cmd, scope: Scope) -> Scope {
    match cmd {
        Cmd::ChatAnswer {
            conversation, ask, ..
        } if crate::chat::asks_a_question(hub, conversation, ask) => Scope::Act,
        // A crewmate of a chat that asks nothing is one that asks nothing.
        Cmd::ChatToCrewmate { conversation, .. }
            if crate::chat::facts(hub, conversation, None)
                .is_some_and(|f| f.mode.as_deref() == Some("bypassPermissions")) =>
        {
            Scope::Approve
        }
        _ => scope,
    }
}

/// The refusal of a chat command no phone may send.
pub(super) fn refused(why: &str) -> atlas_core::progress::Failure {
    atlas_core::progress::Coded::new(
        crate::chat::error::FORBIDDEN,
        json!({"reason": why, "next": "atlas chat list"}),
        "this is done on the computer the chat is on",
    )
    .into()
}

/// Leave out of `v` what an approval card says a call would do: a phone without `approve` sees that one waits.
pub(super) fn hide_inputs(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.get("kind").and_then(Value::as_str) == Some("approval") && m.contains_key("tool") {
                m.retain(|k, _| matches!(k.as_str(), "id" | "tool" | "kind"));
                return;
            }
            m.values_mut().for_each(hide_inputs);
        }
        Value::Array(a) => a.iter_mut().for_each(hide_inputs),
        _ => {}
    }
}

/// [`hide_inputs`] of a push line.
pub(super) fn hide_in_line(line: String) -> String {
    if !line.contains(r#""kind":"approval""#) {
        return line;
    }
    match serde_json::from_str::<Value>(&line) {
        Ok(mut v) => {
            hide_inputs(&mut v);
            v.to_string()
        }
        Err(_) => String::new(),
    }
}
