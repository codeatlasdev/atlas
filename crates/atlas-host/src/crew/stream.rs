//! The reply of a running task as it is written (R12 of the crew roadmap, #709): `crew_text` chunks beside the numbered
//! `crew_run` events of N2 (`run_events`).
//!
//! ```text
//! {"ev":"crew_text","crewmate_id":"c1","task_id":"t1","message_id":"a1b2c3d4","offset":0,"text":"Looking at the",
//!  "after_seq":3}
//! {"ev":"crew_text","crewmate_id":"c1","task_id":"t1","message_id":"a1b2c3d4","offset":14,"text":"","after_seq":3,"end":true}
//! ```
//!
//! * **A channel of its own, not numbered events.** A chunk is placed by `(message_id, offset)`, where `offset` counts
//!   Unicode scalar values of the text already sent for that message: a client that holds `n` characters appends a chunk
//!   at `offset == n`, trims the overlap of one below it and reads [`Streams::since`] (`crew_text_since`) for one above.
//!   `after_seq` is the newest `crew_run` number when the chunk was written, so `(after_seq, message_id, offset)` is a
//!   total order with the numbered events. Text takes no `seq`: a client that never asked for it (`crew_stream`) must see
//!   no gap, and at the 12 characters per delta the engines write it would fill the events file in minutes.
//! * **A live view, never stored.** hostd holds at most [`HELD_MAX`] bytes of a running task's text in memory (whole
//!   messages dropped oldest first), a message stops streaming at [`MESSAGE_MAX`] bytes (`truncated`), and everything
//!   goes when the task settles: the truth of a finished reply is the task (`reply`, `reply_full`).
//! * **Coalesced.** A chunk goes out when [`FLUSH_BYTES`] are waiting or [`FLUSH_AFTER`] has passed since the first
//!   waiting character, and at the end of a message: about 7 pushes a second per task, not one per engine delta.
//! * **Scrubbed with a hold-back.** A crewmate's secret can fall across two deltas, and a per-delta replace would pass
//!   both halves. The tail of the waiting text that is the start of a secret is held until the next delta decides, and
//!   the end of a message releases everything ([`Holdback`]).
//! * **Only the crewmate's words.** The engines' sinks (`engine::TextEvent`) never carry thinking, the partial input of a
//!   tool call or a sub-agent's text.

use std::collections::HashMap;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::events;
use crate::protocol::PUSH_STREAM;
use crate::server::Hub;

/// Waiting text is pushed when it reaches this many bytes.
pub(crate) const FLUSH_BYTES: usize = 1024;
/// ... or this long after the first character of it arrived.
pub(crate) const FLUSH_AFTER: Duration = Duration::from_millis(150);
/// The most text of one message that is streamed, in bytes; the rest is in the settled reply.
pub(crate) const MESSAGE_MAX: usize = 128 * 1024;
/// The most text hostd holds for one task, in bytes.
pub(crate) const HELD_MAX: usize = 256 * 1024;
/// The most text one `crew_text_since` returns, in bytes.
pub(crate) const PAGE_MAX: usize = 64 * 1024;

/// Text written piece by piece, with a crewmate's secrets kept out of every piece however it is split.
pub(crate) struct Holdback {
    secrets: Vec<(String, String)>,
    /// What was written and not yet released.
    raw: String,
}

impl Holdback {
    /// `secrets` as `(name, value)`, longest value first (so one that contains another is replaced whole).
    pub(crate) fn new(secrets: Vec<(String, String)>) -> Self {
        Self {
            secrets,
            raw: String::new(),
        }
    }

    fn replaced(&self, text: &str) -> String {
        let mut out = text.to_string();
        for (name, value) in &self.secrets {
            if out.contains(value.as_str()) {
                out = out.replace(value.as_str(), &format!("[secret:{name}]"));
            }
        }
        out
    }

    /// Take `text` in; the text that is safe to send now, secrets replaced. What may be the start of a secret stays.
    pub(crate) fn push(&mut self, text: &str) -> String {
        self.raw.push_str(text);
        let len = self.raw.len();
        let mut cut = len;
        // The longest tail that is a proper prefix of a secret may be its start.
        for (_, value) in &self.secrets {
            let longest = value.len().saturating_sub(1).min(len);
            for k in (1..=longest).rev() {
                if value.is_char_boundary(k)
                    && self.raw.is_char_boundary(len - k)
                    && self.raw[len - k..] == value[..k]
                {
                    cut = cut.min(len - k);
                    break;
                }
            }
        }
        // A secret that is whole but crosses the cut is held back with it, never sent half.
        loop {
            let mut moved = false;
            for (_, value) in &self.secrets {
                for (i, _) in self.raw.match_indices(value.as_str()) {
                    if i < cut && i + value.len() > cut {
                        cut = i;
                        moved = true;
                    }
                }
            }
            if !moved {
                break;
            }
        }
        let out = self.replaced(&self.raw[..cut]);
        self.raw.drain(..cut);
        out
    }

    /// The end of the message: everything that was held, secrets replaced.
    pub(crate) fn finish(&mut self) -> String {
        let out = self.replaced(&self.raw);
        self.raw.clear();
        out
    }
}

/// A message that ended: everything that was streamed of it, secrets replaced.
pub(crate) struct Settled {
    pub id: String,
    pub text: String,
    pub truncated: bool,
}

/// One message of a turn, as far as it was written.
struct Msg {
    id: String,
    scrub: Holdback,
    /// Released by the scrubber, not yet pushed.
    pending: String,
    /// Everything pushed, for `crew_text_since`.
    text: String,
    /// Characters pushed (the `offset` of the next chunk).
    chars: usize,
    ended: bool,
    truncated: bool,
    /// A flush is scheduled.
    timer: bool,
}

#[derive(Default)]
struct TaskText {
    crewmate: String,
    messages: Vec<Msg>,
}

impl TaskText {
    fn held_bytes(&self) -> usize {
        self.messages.iter().map(|m| m.text.len()).sum()
    }
}

/// One chunk pushed, as the readers inside this process (the AG-UI stream, `crew::agui::serve`) get it: the `crew_text`
/// line without its connection.
#[derive(Debug, Clone)]
pub(crate) struct Chunk {
    pub task_id: String,
    pub message_id: String,
    /// Characters of the message before this chunk.
    pub offset: usize,
    pub text: String,
    /// The newest `crew_run` number when the chunk was written: the chunk comes after that event and before the next.
    pub after_seq: u64,
    pub end: bool,
}

/// The text of every running task: what was pushed of it, and the push.
pub(crate) struct Streams {
    tasks: Mutex<HashMap<String, TaskText>>,
    /// The same chunks, for readers inside this process. A reader too slow to keep up misses some and is told so.
    feed: tokio::sync::broadcast::Sender<std::sync::Arc<Chunk>>,
}

impl Default for Streams {
    fn default() -> Self {
        Self {
            tasks: Mutex::default(),
            feed: tokio::sync::broadcast::channel(2048).0,
        }
    }
}

impl Streams {
    /// Listen to every task's chunks from now on. Subscribe before reading what is held ([`since`](Self::since)), then
    /// trim what the held text already has (`offset`): nothing is missed in between.
    pub(crate) fn subscribe(&self) -> tokio::sync::broadcast::Receiver<std::sync::Arc<Chunk>> {
        self.feed.subscribe()
    }

    /// More of a message of `task`, which belongs to `crewmate`: opens the message when none is open.
    pub(crate) fn delta(&self, hub: &Hub, crewmate: &str, task: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        // The reply being written is a sign of life (`runner::watchdog`).
        hub.crew.runs.touch(task);
        let mut tasks = self.tasks.lock();
        let t = tasks.entry(task.to_string()).or_default();
        if t.messages.last().is_none_or(|m| m.ended) {
            t.crewmate = crewmate.to_string();
            t.messages.push(Msg {
                id: crate::paths::new_id()[..8].to_string(),
                scrub: Holdback::new(hub.crew.audit.secret_pairs(crewmate)),
                pending: String::new(),
                text: String::new(),
                chars: 0,
                ended: false,
                truncated: false,
                timer: false,
            });
        }
        let Some(m) = t.messages.last_mut() else {
            return;
        };
        if m.truncated {
            return;
        }
        let safe = m.scrub.push(text);
        m.pending.push_str(&safe);
        let schedule = if m.pending.len() >= FLUSH_BYTES {
            flush(hub, crewmate, task, m, false);
            false
        } else {
            m.waiting_for_timer()
        };
        trim(t);
        drop(tasks);
        if schedule && let Some(arc) = hub.crew.hub_arc() {
            let task = task.to_string();
            tokio::spawn(async move {
                tokio::time::sleep(FLUSH_AFTER).await;
                arc.crew.streams.due(&arc, &task);
            });
        }
    }

    /// The open message of `task` is complete: everything held back is released and the message is closed.
    pub(crate) fn end(&self, hub: &Hub, crewmate: &str, task: &str) -> Option<Settled> {
        let mut tasks = self.tasks.lock();
        let t = tasks.get_mut(task)?;
        let m = t.messages.last_mut()?;
        if m.ended {
            return None;
        }
        if !m.truncated {
            let rest = m.scrub.finish();
            m.pending.push_str(&rest);
        }
        flush(hub, crewmate, task, m, true);
        m.ended = true;
        let settled = (!m.text.trim().is_empty()).then(|| Settled {
            id: m.id.clone(),
            text: m.text.clone(),
            truncated: m.truncated,
        });
        trim(t);
        settled
    }

    /// The flush a timer asked for.
    fn due(&self, hub: &Hub, task: &str) {
        let mut tasks = self.tasks.lock();
        let Some(t) = tasks.get_mut(task) else { return };
        let crewmate = t.crewmate.clone();
        if let Some(m) = t.messages.last_mut() {
            m.timer = false;
            if !m.pending.is_empty() {
                flush(hub, &crewmate, task, m, false);
            }
        }
        trim(t);
    }

    /// The task settled: what was held of it goes.
    pub(crate) fn forget(&self, task: &str) {
        self.tasks.lock().remove(task);
    }

    /// `CrewTextSince`: what is held of `task` from `from` (a message and the characters of it the client has), at most
    /// [`PAGE_MAX`] bytes. `settled` says the task is over: the client reads the task, which holds the whole reply.
    pub(crate) fn since(
        &self,
        hub: &Hub,
        crewmate: &str,
        task: &str,
        from: Option<(&str, usize)>,
    ) -> Result<Value, String> {
        let Some(stored) = hub.crew.store.task(crewmate, task) else {
            return Err(format!("task {task} not found"));
        };
        let settled = matches!(
            super::run_events::phase_of(&stored),
            "done" | "failed" | "cancelled"
        );
        let tasks = self.tasks.lock();
        let mut messages = vec![];
        let mut more = false;
        let mut bytes = 0;
        if !settled && let Some(t) = tasks.get(task) {
            // A `from` that names a message that is gone (dropped for room): everything held is newer than the
            // client's view.
            let mut seen = from.is_none_or(|(id, _)| t.messages.iter().all(|m| m.id != id));
            for m in &t.messages {
                let mut start = 0;
                if !seen {
                    match from {
                        Some((id, offset)) if id == m.id => {
                            seen = true;
                            start = offset.min(m.chars);
                        }
                        // A message before the client's: it has it.
                        _ => continue,
                    }
                }
                let skip = m
                    .text
                    .char_indices()
                    .nth(start)
                    .map_or(m.text.len(), |(i, _)| i);
                let text = &m.text[skip..];
                if text.is_empty() && !m.ended {
                    continue;
                }
                let room = PAGE_MAX.saturating_sub(bytes);
                let mut take = text.len().min(room);
                while !text.is_char_boundary(take) {
                    take -= 1;
                }
                if take < text.len() {
                    more = true;
                }
                bytes += take;
                messages.push(json!({
                    "message_id": m.id,
                    "start": start,
                    "text": &text[..take],
                    "ended": m.ended && take == text.len(),
                    "truncated": m.truncated,
                }));
                if more {
                    break;
                }
            }
        }
        Ok(json!({ "messages": messages, "settled": settled, "more": more }))
    }
}

impl Msg {
    /// Whether a timer must be started for the text waiting: only the first waiting character starts one.
    fn waiting_for_timer(&mut self) -> bool {
        if self.pending.is_empty() || self.timer {
            return false;
        }
        self.timer = true;
        true
    }
}

/// Push what `m` has released as one chunk; `end` closes the message.
fn flush(hub: &Hub, crewmate: &str, task: &str, m: &mut Msg, end: bool) {
    m.timer = false;
    let mut text = std::mem::take(&mut m.pending);
    let room = MESSAGE_MAX.saturating_sub(m.text.len());
    let mut cut_now = false;
    if text.len() > room {
        let mut take = room;
        while !text.is_char_boundary(take) {
            take -= 1;
        }
        text.truncate(take);
        m.truncated = true;
        cut_now = true;
    }
    if text.is_empty() && !end && !cut_now {
        return;
    }
    let offset = m.chars;
    m.chars += text.chars().count();
    m.text.push_str(&text);
    let after_seq = hub.crew.runs.newest(hub, crewmate, task);
    let feed = &hub.crew.streams.feed;
    if feed.receiver_count() > 0 {
        let _ = feed.send(std::sync::Arc::new(Chunk {
            task_id: task.to_string(),
            message_id: m.id.clone(),
            offset,
            text: text.clone(),
            after_seq,
            end,
        }));
    }
    let line = events::text(
        crewmate,
        task,
        &m.id,
        offset,
        &text,
        after_seq,
        end,
        m.truncated,
    )
    .to_string();
    hub.broadcast_text(PUSH_STREAM, line);
}

/// Hold no more than [`HELD_MAX`] bytes for a task: whole ended messages, oldest first.
fn trim(t: &mut TaskText) {
    while t.held_bytes() > HELD_MAX && t.messages.len() > 1 && t.messages[0].ended {
        t.messages.remove(0);
    }
}

#[cfg(test)]
mod tests;
