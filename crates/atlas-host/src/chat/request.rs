//! How a request line becomes a [`Request`] when its command is one of an enum of its own: the chat's, the computers'.

use serde::Deserialize;
use serde_json::Value;

use crate::protocol::{HostCmd, Request};

/// A [`Request`] whose command is one of `C`.
#[derive(Deserialize)]
struct Apart<C> {
    id: u64,
    #[serde(default)]
    via: Option<String>,
    #[serde(flatten)]
    cmd: C,
}

impl Request {
    /// The request of one line. A chat's or a computer's command is read apart, so both it and a command of
    /// [`HostCmd`] with wrong arguments keep their own error.
    pub fn from_line(line: &str) -> serde_json::Result<Self> {
        serde_json::from_str(line).or_else(|e| match serde_json::from_str::<Value>(line) {
            Ok(raw) => apart(&raw).unwrap_or(Err(e)),
            Err(_) => Err(e),
        })
    }

    /// [`from_line`](Self::from_line) for a line already read as JSON.
    pub fn from_value(raw: &Value) -> serde_json::Result<Self> {
        apart(raw).unwrap_or_else(|| Self::deserialize(raw))
    }
}

/// `None`: the command is one of [`HostCmd`]'s own.
fn apart(raw: &Value) -> Option<serde_json::Result<Request>> {
    let name = raw["cmd"].as_str()?;
    if name.starts_with("chat_") {
        return Some(read(raw, HostCmd::Chat));
    }
    if name.starts_with("channel_") {
        return Some(read(raw, HostCmd::Channel));
    }
    if name.starts_with("project_folder_") {
        return Some(read(raw, HostCmd::Folder));
    }
    if name.starts_with("clone_") {
        return Some(read(raw, HostCmd::Clone));
    }
    (name.starts_with("computer_") || name == "folder_list").then(|| read(raw, HostCmd::Computer))
}

fn read<'a, C: Deserialize<'a>>(
    raw: &'a Value,
    wrap: fn(C) -> HostCmd,
) -> serde_json::Result<Request> {
    Apart::<C>::deserialize(raw).map(|r| Request {
        id: r.id,
        via: r.via,
        cmd: wrap(r.cmd),
    })
}
