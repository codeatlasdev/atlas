//! Pictures of a task in its run's feed, by reference, with what a client needs to reserve its place. **Never the
//! bytes**: a client reads them with `crewmate_attachment`, under that command's access rules.
//!
//! * The images the task already keeps (`crew::attachments`: what the person sent, what the agent captured): `name` is
//!   the attachment's.
//! * The images an engine's tool result holds: kept as the project chat keeps them (`chat::pictures`: one file by its
//!   hash, one thumbnail, bounded) under the task's attachments, so they are deleted with them; `name` is the hash, and
//!   `<hash>.thumb` the thumbnail.

use std::collections::BTreeSet;
use std::path::Path;

use image::ImageReader;
use serde_json::Value;

use super::{RunEvent, RunLog};
use crate::chat::pictures;
use crate::crew::attachments::{self, Attachment, SOURCE_AGENT};
use crate::crew::store::{Task, TaskState};
use crate::server::Hub;

/// The most pictures of a task's engine that are kept.
const MAX_ENGINE: usize = 100;
/// The longest a `target` is, in characters.
const MAX_TARGET: usize = 200;

fn size_of(path: &Path) -> Option<(u32, u32)> {
    // tree-access: hostd's own copy in the crew store, never a crewmate's tree
    ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// What a picture of a call is of: the page, the file or the device its input names.
fn target_of(input: &Value) -> Option<&str> {
    ["url", "file_path", "filePath", "path", "device"]
        .iter()
        .find_map(|k| input[*k].as_str())
}

/// Where a picture of a call of `tool` came from.
fn origin_of(tool: &str) -> &'static str {
    let tool = tool.to_ascii_lowercase();
    if tool == "read" {
        "read"
    } else if ["browser", "screenshot", "playwright", "chrome"]
        .iter()
        .any(|w| tool.contains(w))
    {
        "browser"
    } else {
        "tool"
    }
}

fn target(hub: &Hub, crewmate_id: &str, target: Option<&str>) -> Option<String> {
    let scrubbed = hub.crew.audit.scrubbed_full(crewmate_id, target?);
    Some(scrubbed.chars().take(MAX_TARGET).collect())
}

/// The hashes of the pictures the stored events of a task already name: a hostd started again says none twice.
fn said(hub: &Hub, crewmate_id: &str, task_id: &str) -> BTreeSet<String> {
    let (lines, _) = hub.crew.store.read_run_events(crewmate_id, task_id);
    lines
        .iter()
        .filter(|l| l.contains(r#""type":"picture""#))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v["event"]["hash"].as_str().map(str::to_string))
        .collect()
}

impl RunLog {
    /// Those of `hashes` not said yet for `task`, now said.
    fn unsaid(&self, hub: &Hub, crewmate_id: &str, task_id: &str, hashes: &[&str]) -> Vec<bool> {
        let stored = self
            .open(task_id, |o| o.pictures.is_none())
            .then(|| said(hub, crewmate_id, task_id));
        self.open(task_id, |o| {
            let seen = o.pictures.get_or_insert_with(|| stored.unwrap_or_default());
            hashes.iter().map(|h| seen.insert(h.to_string())).collect()
        })
    }

    /// Say each picture of the running `task` that was not said yet; `of` is the page a capture was taken of.
    pub(crate) fn pictures(&self, hub: &Hub, crewmate_id: &str, task: &Task, of: Option<&str>) {
        if task.state != TaskState::Running || task.attachments.is_empty() {
            return;
        }
        let hashes: Vec<&str> = task.attachments.iter().map(|a| a.sha256.as_str()).collect();
        let fresh = self.unsaid(hub, crewmate_id, &task.id, &hashes);
        let call_id = self.open(&task.id, |o| o.running.last().cloned());
        let dir = attachments::task_dir(&hub.crew.store, crewmate_id, &task.id);
        let of = target(hub, crewmate_id, of);
        let new: Vec<&Attachment> = task
            .attachments
            .iter()
            .zip(fresh)
            .filter_map(|(a, fresh)| fresh.then_some(a))
            .collect();
        for a in new {
            // A name that carries a secret cannot be said, and a changed one would fetch nothing.
            if hub.crew.audit.scrubbed_full(crewmate_id, &a.name) != a.name {
                continue;
            }
            let size = size_of(&dir.join(&a.name));
            let captured = a.source == SOURCE_AGENT;
            let event = RunEvent::Picture {
                hash: Some(a.sha256.clone()),
                name: Some(a.name.clone()),
                state: None,
                mime: Some(a.mime.clone()),
                width: size.map(|s| s.0),
                height: size.map(|s| s.1),
                bytes: a.bytes_len,
                origin: if captured { "browser" } else { "person" },
                alt: Some(a.name.clone()),
                target: of.clone().filter(|_| captured),
                // What the person sent belongs to no call.
                call_id: call_id.clone().filter(|_| captured),
                parent: None,
            };
            self.emit(hub, crewmate_id, &task.id, event);
        }
    }

    /// Keep and say the pictures a call's result holds. Only bytes the engine sent: a path it names is never read.
    pub(super) fn engine_pictures(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        (call, tool, input): (&str, &str, &Value),
        sources: &[Value],
    ) {
        let dir = attachments::task_dir(&hub.crew.store, crewmate_id, task_id);
        let of = target(hub, crewmate_id, target_of(input));
        let origin = origin_of(tool);
        for source in sources.iter().filter(|s| s["data"].is_string()) {
            let full = self.open(task_id, |o| {
                o.pictures.as_ref().is_some_and(|p| p.len() >= MAX_ENGINE)
            });
            if full {
                return;
            }
            let Some(kept) = pictures::keep(&dir, source, origin) else {
                continue;
            };
            let hash = kept["hash"].as_str().map(str::to_string);
            if let Some(hash) = &hash
                && !self.unsaid(hub, crewmate_id, task_id, &[hash])[0]
            {
                continue;
            }
            let number = |k: &str| kept[k].as_u64().and_then(|n| u32::try_from(n).ok());
            let event = RunEvent::Picture {
                name: hash.clone(),
                // `too_big` and `failed` have no file: said, so the step shows that there was one.
                state: match kept["state"].as_str() {
                    Some("too_big") => Some("too_big"),
                    Some("ready") => None,
                    _ => Some("failed"),
                },
                hash,
                mime: kept["media"].as_str().map(str::to_string),
                width: number("width"),
                height: number("height"),
                bytes: kept["bytes"].as_u64().unwrap_or(0),
                origin,
                alt: of.clone(),
                target: of.clone(),
                call_id: Some(call.to_string()),
                parent: None,
            };
            self.emit(hub, crewmate_id, task_id, event);
        }
    }
}

/// The task `task_id` got a picture of the page `of` while it runs (a capture attaches without a broadcast of the task).
pub(crate) fn pictured(hub: &Hub, crewmate_id: &str, task_id: &str, of: Option<&str>) {
    if let Some(task) = hub.crew.store.task(crewmate_id, task_id) {
        hub.crew.runs.pictures(hub, crewmate_id, &task, of);
    }
}

/// `name` of `crewmate_attachment` when it is an engine's picture of the task: `<hash>` or `<hash>.thumb`, with its
/// record and bytes. `None`: no such picture.
pub(crate) fn engine_file(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    name: &str,
) -> Option<(Attachment, Vec<u8>)> {
    let hash = name.strip_suffix(".thumb").unwrap_or(name);
    // The name is the client's word, and names a file.
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let dir = attachments::task_dir(&hub.crew.store, crewmate_id, task_id);
    // tree-access: hostd's own copy in the crew store, never a crewmate's tree
    let bytes = std::fs::read(dir.join("pictures").join(name)).ok()?;
    let a = Attachment {
        name: name.to_string(),
        mime: attachments::sniff(&bytes)?.to_string(),
        bytes_len: bytes.len() as u64,
        sha256: hash.to_string(),
        path: String::new(),
        source: SOURCE_AGENT.to_string(),
    };
    Some((a, bytes))
}
