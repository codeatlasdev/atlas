//! A transcript as a conversation, fed one line at a time (`history` says what a line becomes), holding its newest
//! items only, and which of them changed since a revision.

use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};

use super::history::{
    COMPACTION_CHARS, attach_result, clean_title, clip, push_advisor, push_codex, push_message,
    push_results,
};

/// Items a [`Timeline`] keeps in memory: more than the most one reply asks for; older ones are read again by range.
const KEEP_ITEMS: usize = 1200;
const KEEP_BYTES: usize = 4 << 20;
/// One item in this many remembers where its line starts, for reading older ones.
const MARK: usize = 200;
/// Changes remembered, so a client some revisions behind still gets only what changed.
const LOG: usize = 128;
/// Intents still waiting for their call.
const PENDING_INTENTS: usize = 64;

struct Item {
    value: Value,
    bytes: usize,
}

/// A transcript as a conversation, fed one line at a time, holding its newest items only.
#[derive(Default)]
pub struct Timeline {
    items: VecDeque<Item>,
    /// The index of `items[0]` among all the items of the file.
    first: usize,
    bytes: usize,
    /// Tool call id → item index, to attach its result.
    calls: HashMap<String, usize>,
    /// `tool_execution_start` intents whose call has not been seen.
    intents: HashMap<String, String>,
    /// Item count before a line, and where the line starts.
    marks: Vec<(usize, u64)>,
    pub title: Option<String>,
    /// The lowest index changed since the last [`commit`](Self::commit).
    dirty: Option<usize>,
    /// Moves when items or the title change.
    pub version: u64,
    log: VecDeque<(u64, usize)>,
    /// Keep every item (reading a range).
    unbounded: bool,
}

impl Timeline {
    /// The number of items of the file so far.
    pub fn total(&self) -> usize {
        self.first + self.items.len()
    }

    /// Fold one line, which starts at byte `offset`.
    pub fn add(&mut self, v: &Value, offset: u64) {
        if !self.unbounded
            && self
                .marks
                .last()
                .is_none_or(|(n, _)| self.total() >= n + MARK)
        {
            self.marks.push((self.total(), offset));
        }
        match v["type"].as_str() {
            Some("title" | "title_change") => {
                if let Some(t) = clean_title(v["title"].as_str().unwrap_or_default()) {
                    self.retitle(&t);
                }
            }
            Some("session") => {
                if self.title.is_none()
                    && let Some(t) = clean_title(v["title"].as_str().unwrap_or_default())
                {
                    self.retitle(&t);
                }
            }
            Some("message" | "user" | "assistant") => push_message(&v["message"], self),
            Some("response_item") => push_codex(&v["payload"], self),
            Some("custom") if v["customType"] == "tool_execution_start" => {
                if let (Some(id), Some(i)) = (
                    v["data"]["toolCallId"].as_str(),
                    v["data"]["intent"].as_str(),
                ) {
                    self.intent(id, i);
                }
            }
            Some("custom_message") if v["customType"] == "async-result" => push_results(v, self),
            Some("custom_message") if v["customType"] == "advisor" => push_advisor(v, self),
            Some("compaction") => {
                let t = v["shortSummary"]
                    .as_str()
                    .or_else(|| v["summary"].as_str())
                    .unwrap_or_default()
                    .trim();
                self.push(json!({"kind": "compaction", "text": clip(t, COMPACTION_CHARS)}));
            }
            _ => {}
        }
    }

    pub fn retitle(&mut self, title: &str) {
        if self.title.as_deref() != Some(title) {
            self.title = Some(title.to_string());
            self.touch(self.total());
        }
    }

    fn touch(&mut self, index: usize) {
        self.dirty = Some(self.dirty.map_or(index, |d| d.min(index)));
    }

    pub(super) fn push(&mut self, value: Value) {
        self.touch(self.total());
        let bytes = 120
            + ["text", "detail", "output", "intent", "agents"]
                .iter()
                .map(|k| match &value[*k] {
                    Value::String(s) => s.len(),
                    Value::Array(a) => a.len() * 500,
                    _ => 0,
                })
                .sum::<usize>();
        self.bytes += bytes;
        self.items.push_back(Item { value, bytes });
        while !self.unbounded
            && self.items.len() > 1
            && (self.items.len() > KEEP_ITEMS || self.bytes > KEEP_BYTES)
        {
            if let Some(old) = self.items.pop_front() {
                self.bytes -= old.bytes;
                if let Some(id) = old.value["id"].as_str() {
                    self.calls.remove(id);
                }
                self.first += 1;
            }
        }
    }

    /// Push a tool call, so its result and intent find it.
    pub(super) fn call(&mut self, id: String, mut item: Value) {
        if let Some(i) = self.intents.remove(&id)
            && item["intent"].is_null()
        {
            item["intent"] = json!(i);
        }
        self.calls.insert(id, self.total());
        self.push(item);
    }

    fn item_of(&mut self, id: &str) -> Option<(usize, &mut Item)> {
        let index = *self.calls.get(id)?;
        let item = self.items.get_mut(index.checked_sub(self.first)?)?;
        Some((index, item))
    }

    pub(super) fn intent(&mut self, id: &str, intent: &str) {
        match self.item_of(id) {
            Some((index, item)) => {
                if item.value["intent"].is_null() {
                    item.value["intent"] = json!(intent);
                    self.touch(index);
                }
            }
            None => {
                if self.intents.len() >= PENDING_INTENTS {
                    self.intents.clear();
                }
                self.intents.insert(id.to_string(), intent.to_string());
            }
        }
    }

    pub(super) fn result(&mut self, id: &str, content: &Value, error: bool) {
        let Some((index, item)) = self.item_of(id) else {
            return;
        };
        let grew = attach_result(&mut item.value, content, error);
        item.bytes += grew;
        self.bytes += grew;
        self.touch(index);
    }

    /// Close a batch of lines: one new version when something changed.
    pub fn commit(&mut self) {
        let Some(from) = self.dirty.take() else {
            return;
        };
        self.version += 1;
        if self.log.len() == LOG {
            self.log.pop_front();
        }
        self.log.push_back((self.version, from));
    }

    /// The index from which items differ from what a client saw at `version`; `None` when that is too long ago.
    pub fn changed_since(&self, version: u64) -> Option<usize> {
        if version > self.version || self.log.front().is_some_and(|(v, _)| *v > version + 1) {
            return None;
        }
        Some(
            self.log
                .iter()
                .filter(|(v, _)| *v > version)
                .map(|(_, from)| *from)
                .min()
                .unwrap_or_else(|| self.total()),
        )
    }

    /// The items kept with an index of `from` or later, and the index of the first of them.
    pub fn since(&self, from: usize) -> (usize, impl DoubleEndedIterator<Item = &Value>) {
        let start = from.clamp(self.first, self.total());
        (
            start,
            self.items.range(start - self.first..).map(|i| &i.value),
        )
    }

    /// The last mark at or before item `index`: (item count there, byte offset).
    pub fn mark_before(&self, index: usize) -> (usize, u64) {
        self.marks
            .iter()
            .rev()
            .find(|(n, _)| *n <= index)
            .copied()
            .unwrap_or((0, 0))
    }

    /// A timeline that continues at item `first` and keeps all it is fed.
    pub fn at(first: usize) -> Self {
        Self {
            first,
            unbounded: true,
            ..Self::default()
        }
    }
}
