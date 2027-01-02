//! The events of one chat: numbered, written to its record before they are pushed as `chat_run`; the text of a message
//! as it is written goes out as `chat_text`, like `crew_text`. Nothing here reaches a crew store.

use std::collections::HashSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use super::record::Log;
use crate::engine_events::RunEvent;
use crate::protocol::PUSH_CHAT;
use crate::server::Hub;

/// Waiting text is pushed when it reaches this many bytes (or after `crew::stream::FLUSH_AFTER`).
const FLUSH_BYTES: usize = 1024;
/// How much of a running call's output is shown.
const PEEK_LINES: usize = 6;
/// The most of one string of a call's input an event carries, in characters, and of the input whole, in bytes.
const INPUT_TEXT: usize = 20_000;
const INPUT_MAX: usize = 64 * 1024;

/// The message being written.
/// Which part of the thread a reply carries, so it fits one line.
#[derive(Clone, Copy)]
pub(crate) struct Page {
    /// Only what came before this `seq`.
    pub before: Option<u64>,
    pub limit: usize,
    pub bytes: usize,
}

impl Page {
    /// Keep the newest of `events` that fit, and say whether older ones were left out. Text being written has no `seq`
    /// and belongs to the newest page.
    fn cut(self, events: &mut Vec<&Value>) -> bool {
        if let Some(before) = self.before {
            events.retain(|v| v["seq"].as_u64().is_some_and(|s| s < before));
        }
        let (mut bytes, mut kept) = (0, 0);
        for v in events.iter().rev() {
            bytes += v.to_string().len() + 1;
            if kept >= self.limit || (bytes > self.bytes && kept > 0) {
                break;
            }
            kept += 1;
        }
        let left = events.len() - kept;
        events.drain(..left);
        left > 0
    }
}

struct Live {
    id: String,
    turn: String,
    /// Waiting to be pushed, and the characters pushed before it (the next chunk's `offset`).
    text: String,
    offset: usize,
    /// Characters to come that a client was given before the journal said so.
    given: usize,
}

pub(crate) struct Feed {
    conversation: String,
    log: Log,
    /// Which numbering this is: a new record starts over.
    generation: u64,
    seq: u64,
    live: Option<Live>,
    /// The last lines pushed of a running call.
    peek: (String, String),
    /// Lines waiting to be written together ([`Feed::batch`]).
    held: Option<Vec<String>>,
    /// The input of the engine's journal being applied, named on each event it makes, and how many of its events
    /// the record holds already.
    src: Option<String>,
    skip: usize,
    /// The message being written was rebuilt and its pushed part not yet set apart.
    #[cfg_attr(windows, allow(dead_code))]
    restored: bool,
}

pub(crate) fn now() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// The byte where the first `chars` characters of `text` end.
fn after(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(at, _)| at)
}

/// Cap every string of a value.
fn bound_strings(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let Some((at, _)) = s.char_indices().nth(INPUT_TEXT) {
                s.truncate(at);
                s.push('…');
            }
        }
        Value::Array(a) => a.iter_mut().for_each(bound_strings),
        Value::Object(m) => m.values_mut().for_each(bound_strings),
        _ => {}
    }
}

/// Cap what a call takes of the record: its card (`ask`) and its `detail` repeat what the call was given. A form's
/// `html` is left whole: cut, it is no form.
fn bound_call(extra: &mut Map<String, Value>) {
    for key in ["detail", "ask"] {
        let Some(Value::Object(call)) = extra.get_mut(key) else {
            continue;
        };
        for (name, value) in call.iter_mut() {
            if name != "html" {
                bound_strings(value);
            }
        }
        if let Some(input) = call.get_mut("input") {
            let whole = input.to_string();
            if whole.len() > INPUT_MAX {
                let preview: String = whole.chars().take(INPUT_TEXT).collect();
                *input = json!({"truncated": true, "bytes": whole.len(), "preview": preview});
            }
        }
    }
}

fn lines(log: &str) -> impl DoubleEndedIterator<Item = Value> + '_ {
    log.lines().filter_map(|l| serde_json::from_str(l).ok())
}

fn said_in(log: &str) -> Vec<(bool, String)> {
    lines(log)
        .filter_map(|v| {
            if let Some(t) = v["prompt"]["text"].as_str() {
                // Another agent's words are not handed on as the person's.
                let said = match v["prompt"]["from"]["name"].as_str() {
                    Some(name) => crate::mail::envelope_of(name, t),
                    None => t.to_string(),
                };
                return Some((true, said));
            }
            // A helper's words are not the agent's.
            (v["event"]["type"] == "message" && v["event"]["parent"].is_null())
                .then(|| Some((false, v["event"]["text"].as_str()?.to_string())))?
        })
        .collect()
}

/// Of the turn whose prompt is `client_id`: how it ended, and the last words of the agent in it.
pub(super) fn turn_in(dir: &Path, client_id: &str) -> Option<(Option<String>, String)> {
    let log = Log::events(dir).read();
    let mut all = lines(&log).skip_while(|v| v["prompt"]["client_id"] != client_id);
    let turn = all.next()?["turn"].as_str()?.to_string();
    let (mut ended, mut text) = (None, String::new());
    for v in all.filter(|v| v["turn"] == turn.as_str()) {
        let event = &v["event"];
        match (event["type"].as_str(), event["phase"].as_str()) {
            (Some("message"), _) if event["parent"].is_null() => {
                text = event["text"].as_str().unwrap_or_default().to_string();
            }
            (Some("phase"), Some(phase @ ("done" | "failed" | "cancelled"))) => {
                ended = Some(phase.to_string());
                break;
            }
            _ => {}
        }
    }
    Some((ended, text))
}

/// [`Feed::words`] of the record in `dir`, whoever has it open.
pub(crate) fn words_in(dir: &Path) -> Vec<(bool, String)> {
    said_in(&Log::events(dir).read())
}

impl Feed {
    /// The feed of the record in `dir`, numbering on from what it holds, under a new `gen`: a power cut may have taken
    /// lines a client already saw (only some are flushed), and their numbers, given again, would be skipped by its
    /// `chat_since`. So a client reads the thread whole once after a restart.
    pub(crate) fn open(conversation: String, dir: &Path) -> Self {
        let log = Log::events(dir);
        let text = log.read();
        let last = lines(&text).rev().find(|v| v["ev"] == "chat_run");
        let now = now().as_millis() as u64;
        let (generation, seq) = last.map_or((now, 0), |v| {
            let before = v["gen"].as_u64().unwrap_or_default();
            (now.max(before + 1), v["seq"].as_u64().unwrap_or_default())
        });
        Self {
            conversation,
            log,
            generation,
            seq,
            live: None,
            peek: Default::default(),
            held: None,
            src: None,
            skip: 0,
            restored: false,
        }
    }

    pub(crate) fn source(&mut self, src: Option<String>) {
        self.src = src;
        self.skip = 0;
    }

    /// [`Feed::source`] of an input a hostd that is gone may have applied in part: what it made is not made again.
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn resume(&mut self, src: String) {
        let skip = lines(&self.log.read())
            .filter(|v| v["src"] == src.as_str())
            .count();
        self.source(Some(src));
        self.skip = skip;
    }

    /// Text a hostd that is gone had been given: kept, not pushed.
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn restore_delta(&mut self, turn: &str, id: &str, piece: &str) {
        if self.live.as_ref().is_none_or(|l| l.id != id) {
            self.live = Some(Live {
                id: id.into(),
                turn: turn.into(),
                text: String::new(),
                offset: 0,
                given: 0,
            });
        }
        if let Some(live) = &mut self.live {
            live.text.push_str(piece);
            self.restored = true;
        }
    }

    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn forget_live(&mut self) {
        self.live = None;
    }

    /// Of the text rebuilt, only what the record does not hold waits to be pushed.
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn restore_live(&mut self, hub: &Hub) {
        if !std::mem::take(&mut self.restored) {
            return;
        }
        let Some(live) = &mut self.live else { return };
        let pushed = lines(&self.log.read())
            .filter(|v| v["ev"] == "chat_text" && v["turn"] == live.turn.as_str())
            .filter(|v| v["message_id"] == live.id.as_str())
            .map(|v| {
                let text = v["text"].as_str().unwrap_or_default();
                v["offset"].as_u64().unwrap_or_default() as usize + text.chars().count()
            })
            .max()
            .unwrap_or_default();
        live.given = pushed.saturating_sub(live.text.chars().count());
        let cut = after(&live.text, pushed);
        live.text.drain(..cut);
        live.offset = pushed;
        // Nothing times a push of what was already waiting.
        self.flush(hub);
    }

    #[cfg(all(test, unix))]
    pub(crate) fn writes(&self) -> usize {
        self.log.writes
    }

    fn store(&mut self, line: &str, durable: bool) -> std::io::Result<()> {
        if let Some(held) = &mut self.held {
            held.push(line.into());
            return Ok(());
        }
        self.log.append(line, durable).inspect_err(|e| {
            // i18n-ignore: log
            eprintln!("atlas chat {}: cannot record: {e}", self.conversation);
        })
    }

    /// The events `f` emits, written in one flushed write (all or none) and pushed after it.
    pub(crate) fn batch(&mut self, hub: &Hub, f: impl FnOnce(&mut Self)) -> std::io::Result<()> {
        let seq = self.seq;
        self.held = Some(Vec::new());
        f(self);
        let held = self.held.take().unwrap_or_default();
        if let Err(e) = self.log.append_all(&held) {
            self.seq = seq;
            return Err(e);
        }
        for line in held {
            hub.broadcast_cap(PUSH_CHAT, line);
        }
        Ok(())
    }

    /// Record `event` and push it. `Err`: it is not recorded; the person's message is then not shown either, since it
    /// is not given to the engine.
    pub(crate) fn emit(
        &mut self,
        hub: &Hub,
        turn: &str,
        event: &RunEvent,
        mut extra: Map<String, Value>,
    ) -> std::io::Result<()> {
        // The text of a message before the event that ends it.
        // A helper's message ends nothing of the agent's.
        if matches!(event, RunEvent::Message { parent: None, .. }) {
            self.close(hub);
        }
        if self.skip > 0 {
            self.skip -= 1;
            return Ok(());
        }
        if let Some(src) = &self.src {
            extra.insert("src".into(), src.as_str().into());
        }
        bound_call(&mut extra);
        let prompt = extra.contains_key("prompt");
        self.seq += 1;
        let mut line = json!({
            "ev": "chat_run", "conversation": self.conversation, "turn": turn,
            "seq": self.seq, "gen": self.generation, "ts": now().as_secs(), "event": event,
        });
        if let Value::Object(map) = &mut line {
            map.extend(extra);
        }
        let line = line.to_string();
        let stored = self.store(&line, matches!(event, RunEvent::Phase { .. }));
        if stored.is_err() && prompt {
            self.seq -= 1;
        } else if self.held.is_none() {
            hub.broadcast_cap(PUSH_CHAT, line);
        }
        stored
    }

    /// Does the thread show the message `client_id`?
    pub(crate) fn has_prompt(&self, client_id: &str) -> bool {
        lines(&self.log.read()).any(|v| v["prompt"]["client_id"] == client_id)
    }

    /// The cards the record holds and never resolved.
    pub(crate) fn open_cards(&self) -> Vec<String> {
        let mut open = Vec::new();
        for line in lines(&self.log.read()) {
            let event = &line["event"];
            let Some(req) = event["req"].as_str() else {
                continue;
            };
            match event["type"].as_str() {
                Some("approval_held") => open.push(req.to_string()),
                Some("approval_resolved") => open.retain(|o| o != req),
                _ => {}
            }
        }
        open
    }

    /// How many items of `session`'s own history the record already holds.
    pub(crate) fn imported(&self, session: &str) -> usize {
        lines(&self.log.read())
            .filter(|v| v["import"]["session"] == session)
            .filter_map(|v| v["import"]["upto"].as_u64())
            .max()
            .unwrap_or_default() as usize
    }

    /// More of message `id`. `true`: text started waiting, so a timed [`Feed::flush`] is due.
    pub(crate) fn delta(&mut self, hub: &Hub, turn: &str, id: &str, piece: &str) -> bool {
        if self.live.as_ref().is_some_and(|l| l.id != id) {
            self.close(hub);
        }
        let live = self.live.get_or_insert_with(|| Live {
            id: id.into(),
            turn: turn.into(),
            text: String::new(),
            offset: 0,
            given: 0,
        });
        let was_empty = live.text.is_empty();
        let cut = after(piece, live.given);
        live.given = live.given.saturating_sub(piece.chars().count());
        live.text.push_str(&piece[cut..]);
        if live.text.len() >= FLUSH_BYTES {
            self.flush(hub);
            return false;
        }
        was_empty
    }

    fn push(&mut self, hub: &Hub, end: bool) {
        let Some(mut live) = self.live.take() else {
            return;
        };
        if !live.text.is_empty() || end {
            let mut line = json!({
                "ev": "chat_text", "conversation": self.conversation, "turn": live.turn,
                "message_id": live.id, "offset": live.offset, "text": live.text, "after_seq": self.seq,
            });
            if end {
                line["end"] = true.into();
            }
            let line = line.to_string();
            // Text that cannot be recorded is still shown: the message that ends it says it all.
            let _ = self.store(&line, false);
            hub.broadcast_text(PUSH_CHAT, line);
            live.offset += live.text.chars().count();
            live.text.clear();
        }
        self.live = (!end).then_some(live);
    }

    pub(crate) fn flush(&mut self, hub: &Hub) {
        self.push(hub, false);
    }

    /// The end of the message being written.
    pub(crate) fn close(&mut self, hub: &Hub) {
        self.push(hub, true);
    }

    /// The last lines of a running call: shown live, never recorded.
    pub(crate) fn peek(&mut self, hub: &Hub, turn: &str, call_id: &str, printed: &str) {
        let mut lines: Vec<&str> = printed.trim_end().lines().rev().take(PEEK_LINES).collect();
        lines.reverse();
        let tail = lines.join("\n");
        if (call_id, tail.as_str()) == (self.peek.0.as_str(), self.peek.1.as_str()) {
            return;
        }
        let line = json!({
            "ev": "chat_peek", "conversation": self.conversation, "turn": turn,
            "call_id": call_id, "lines": lines,
        });
        hub.broadcast_text(PUSH_CHAT, line.to_string());
        self.peek = (call_id.into(), tail);
    }

    /// The events after `seq` of numbering `generation` (another, or 0: all there is), and the text of the messages
    /// that never settled.
    pub(crate) fn since(&self, generation: u64, seq: u64, page: Option<Page>) -> Value {
        let after = if generation == self.generation {
            seq
        } else {
            0
        };
        let log = self.log.read();
        let all: Vec<Value> = lines(&log).collect();
        let settled: HashSet<(&str, &str)> = all
            .iter()
            .filter(|v| v["event"]["type"] == "message")
            .filter_map(|v| Some((v["turn"].as_str()?, v["event"]["id"].as_str()?)))
            .collect();
        let first = all.iter().find_map(|v| v["seq"].as_u64());
        let mut events: Vec<&Value> = all
            .iter()
            .filter(|v| match v["seq"].as_u64() {
                Some(s) => s > after,
                None => {
                    v["after_seq"].as_u64().is_some_and(|s| s >= after)
                        && !settled.contains(&(
                            v["turn"].as_str().unwrap_or_default(),
                            v["message_id"].as_str().unwrap_or_default(),
                        ))
                }
            })
            .collect();
        let paged = page.map(|p| p.cut(&mut events));
        let mut reply = json!({
            "gen": self.generation, "seq": self.seq, "events": events,
            "truncated": first.is_some_and(|f| after + 1 < f),
        });
        if let Some(more) = paged {
            reply["more"] = more.into();
            if let Some(first) = reply["events"]
                .as_array()
                .and_then(|e| e.iter().find_map(|v| v["seq"].as_u64()))
            {
                reply["first_seq"] = first.into();
            }
        }
        reply
    }

    /// What was said, as (the person's turn?, text), oldest first: what another engine is handed.
    pub(crate) fn words(&self) -> Vec<(bool, String)> {
        said_in(&self.log.read())
    }
}
