//! How a request line becomes a [`Request`] when its command is one of the chat's.

use serde::Deserialize;
use serde_json::Value;

use crate::protocol::{HostCmd, Request};

/// A [`Request`] whose command is one of [`crate::chat`].
#[derive(Deserialize)]
struct ChatRequest {
    id: u64,
    #[serde(default)]
    via: Option<String>,
    #[serde(flatten)]
    cmd: crate::chat::Cmd,
}

impl Request {
    /// The request of one line. A chat command is read apart, so both it and a command of [`HostCmd`] with wrong
    /// arguments keep their own error.
    pub fn from_line(line: &str) -> serde_json::Result<Self> {
        serde_json::from_str(line).or_else(|e| match serde_json::from_str::<Value>(line) {
            Ok(raw) if is_chat(&raw) => ChatRequest::deserialize(&raw).map(Self::from),
            _ => Err(e),
        })
    }

    /// [`from_line`](Self::from_line) for a line already read as JSON.
    pub fn from_value(raw: &Value) -> serde_json::Result<Self> {
        if is_chat(raw) {
            return ChatRequest::deserialize(raw).map(Self::from);
        }
        Self::deserialize(raw)
    }
}

fn is_chat(raw: &Value) -> bool {
    raw["cmd"].as_str().is_some_and(|c| c.starts_with("chat_"))
}

impl From<ChatRequest> for Request {
    fn from(c: ChatRequest) -> Self {
        Self {
            id: c.id,
            via: c.via,
            cmd: HostCmd::Chat(c.cmd),
        }
    }
}
