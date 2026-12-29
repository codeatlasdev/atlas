//! Recording of real turns, for dry runs (R11, #708). Off until the owner turns it on for a crewmate
//! (`<crewmate dir>/recording.json`, never a field of `crewmate.json`): then each headless turn's stdout is kept as a
//! replay file (`dry_run::script`), `<crewmate dir>/transcripts/<task>-<turn>.replay.jsonl`, 0600, in the crew home
//! the crewmate itself cannot read, after the audit's scrub has taken every secret value out of it. Capped at
//! [`MAX_BYTES`] a turn and [`DEFAULT_KEEP`] files (oldest removed first). Deleted with the crewmate.

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::crew::dry_run::script;
use crate::crew::engine::dry::Body;
use crate::crew::store::CrewStore;
use crate::server::Hub;

const FILE: &str = "recording.json";
const DIR: &str = "transcripts";
pub const MAX_BYTES: usize = 5 << 20;
pub const DEFAULT_KEEP: usize = 20;
pub const MAX_KEEP: usize = 200;

/// `recording.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub enabled: bool,
    #[serde(default = "default_keep")]
    pub keep: usize,
}

fn default_keep() -> usize {
    DEFAULT_KEEP
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            keep: DEFAULT_KEEP,
        }
    }
}

/// The crewmate's setting; off when the file is missing or cannot be read.
pub fn settings(store: &CrewStore, crewmate_id: &str) -> Settings {
    std::fs::read(store.crewmate_dir(crewmate_id).join(FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn set_settings(store: &CrewStore, crewmate_id: &str, s: &Settings) -> std::io::Result<()> {
    let dir = store.crewmate_dir(crewmate_id);
    if !dir.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no such crewmate",
        ));
    }
    let data = serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?;
    crate::paths::write_private(&dir.join(FILE), &data)
}

fn transcripts(store: &CrewStore, crewmate_id: &str) -> PathBuf {
    store.crewmate_dir(crewmate_id).join(DIR)
}

/// The recordings of a crewmate: `(file name, bytes, modified)`, newest first.
pub fn list(store: &CrewStore, crewmate_id: &str) -> Vec<(String, u64, u64)> {
    let mut v: Vec<_> = std::fs::read_dir(transcripts(store, crewmate_id))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let m = e.metadata().ok()?;
            let at = m.modified().ok()?;
            name.ends_with(".replay.jsonl")
                .then_some((name, m.len(), at))
        })
        .collect();
    // Newest first, by the file system's own resolution: two turns in one second are still in order.
    v.sort_by(|a, b| b.2.cmp(&a.2).then(b.0.cmp(&a.0)));
    v.into_iter()
        .map(|(name, len, at)| {
            let secs = at
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            (name, len, secs)
        })
        .collect()
}

/// The text of the recording `reference` names (`task:<id>` is its first turn, `task:<id>:<n>` the nth).
pub fn read(store: &CrewStore, crewmate_id: &str, reference: &str) -> Option<String> {
    read_from(&transcripts(store, crewmate_id), reference)
}

/// [`read`] from a crewmate's transcripts folder.
pub(crate) fn read_from(dir: &std::path::Path, reference: &str) -> Option<String> {
    let rest = reference.strip_prefix("task:")?;
    let (task, turn) = rest.split_once(':').unwrap_or((rest, "1"));
    // A task id and a turn number are the whole name: never a path.
    if task.is_empty()
        || !task
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || !turn.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    std::fs::read_to_string(dir.join(format!("{task}-{turn}.replay.jsonl"))).ok()
}

/// What one turn's engine printed, while it runs.
#[derive(Debug)]
pub struct Recorder {
    buf: Mutex<Vec<u8>>,
    truncated: std::sync::atomic::AtomicBool,
}

impl Recorder {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            buf: Mutex::new(Vec::new()),
            truncated: std::sync::atomic::AtomicBool::new(false),
        })
    }

    pub(crate) fn push(&self, bytes: &[u8]) {
        let mut buf = self.buf.lock();
        let room = MAX_BYTES.saturating_sub(buf.len());
        if bytes.len() > room {
            self.truncated
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        buf.extend_from_slice(&bytes[..bytes.len().min(room)]);
    }

    pub(crate) fn push_line(&self, line: &str) {
        self.push(line.as_bytes());
        self.push(b"\n");
    }
}

/// A recorder for this turn when the crewmate's recording is on.
pub(crate) fn start(hub: &Hub, crewmate_id: &str) -> Option<Arc<Recorder>> {
    settings(&hub.crew.store, crewmate_id)
        .enabled
        .then(Recorder::new)
}

impl Recorder {
    /// Write the turn as a replay file of `engine_kind`, scrubbed. A turn that printed nothing writes nothing.
    pub(crate) fn finish(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        engine_kind: &str,
        prompt: &str,
    ) {
        let raw = std::mem::take(&mut *self.buf.lock());
        let Some(body) = [Body::Claude, Body::Codex, Body::Opencode, Body::Omp]
            .into_iter()
            .find(|b| b.kind() == engine_kind)
        else {
            return;
        };
        if raw.is_empty() {
            return;
        }
        let text = hub
            .crew
            .audit
            .scrubbed_full(crewmate_id, &String::from_utf8_lossy(&raw));
        let sha = {
            use sha2::{Digest, Sha256};
            Sha256::digest(prompt.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let mut header: serde_json::Value = serde_json::from_str(&script::header(
            body,
            "recorded",
            None,
            Some(task_id),
            &sha,
            crate::crew::now_s(),
        ))
        .unwrap_or_default();
        if self.truncated.load(std::sync::atomic::Ordering::Relaxed) {
            header["truncated"] = serde_json::json!(true);
        }
        let dir = transcripts(&hub.crew.store, crewmate_id);
        // tree-access: hostd's own crew home, never a crewmate's tree
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let turn = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{task_id}-"))
            })
            .count()
            + 1;
        let out = format!("{header}\n{}", text.trim_end_matches('\n')) + "\n";
        let path = dir.join(format!("{task_id}-{turn}.replay.jsonl"));
        if let Err(e) = crate::paths::write_private(&path, out.as_bytes()) {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {crewmate_id} task {task_id}: cannot write the recording: {e}"
            );
            return;
        }
        let keep = settings(&hub.crew.store, crewmate_id)
            .keep
            .clamp(1, MAX_KEEP);
        for (name, _, _) in list(&hub.crew.store, crewmate_id).into_iter().skip(keep) {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
}

/// A reader that tells a recorder what it reads .
pub(crate) struct TeeRead {
    pub(crate) inner: Box<dyn tokio::io::AsyncRead + Unpin + Send>,
    pub(crate) rec: std::sync::Arc<Recorder>,
}

impl tokio::io::AsyncRead for TeeRead {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let r = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
        if let std::task::Poll::Ready(Ok(())) = &r {
            self.rec.push(&buf.filled()[before..]);
        }
        r
    }
}
