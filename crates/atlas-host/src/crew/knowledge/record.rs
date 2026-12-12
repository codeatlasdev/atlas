//! One knowledge record as a line of `knowledge/<scope>.jsonl`, and the rules every writer applies to its text.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::MAX_TEXT;
use crate::crew::actor::Actor;
use crate::crew::store::Taint;
use crate::crew::store::run::RunParent;

/// The format of a line; a reader that finds a bigger one keeps the line as it is (`store`).
pub(crate) const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    /// Read by crewmates: injected into prompts and found by a search.
    Active,
    /// Written by an agent under a policy that asks the owner, or by a tainted task: nobody reads it yet.
    Pending,
    /// Hidden from every agent; kept until the owner deletes it or [`super::store::KEEP_RETRACTED_DAYS`] pass.
    Retracted,
}

impl Status {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "active" => Some(Self::Active),
            "pending" => Some(Self::Pending),
            "retracted" => Some(Self::Retracted),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Confidence {
    Low,
    Medium,
    High,
}

impl Confidence {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceKind {
    /// A crewmate's agent, through a hook route.
    Agent,
    /// The owner, from a client.
    Owner,
    /// hostd itself (reserved: R2's progress evidence).
    System,
}

/// Who wrote a record, as hostd saw it: never a word of the writer's own arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Source {
    pub kind: SourceKind,
    /// The crewmate whose token made the call (an agent's record).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crewmate: Option<String>,
    /// The running task its pane key named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The task that task descends from, and how deep (its run record).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<RunParent>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub depth: u32,
    /// The person (an owner's record).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<Actor>,
    /// Who wrote the text before the owner rewrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Box<Source>>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Source {
    pub(crate) fn owner(actor: Actor) -> Self {
        Self {
            kind: SourceKind::Owner,
            crewmate: None,
            task: None,
            parent: None,
            depth: 0,
            actor: Some(actor),
            previous: None,
        }
    }
}

/// The owner's decision about a record: who, when, and what it was before (so `restore` gives it back).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Decided {
    pub by: Actor,
    pub ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Status>,
}

/// A version of a record: the last line of an id in its file is the record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Record {
    pub v: u32,
    pub id: String,
    pub rev: u32,
    /// `crew`, `team:<id>`, `project:<url>` or `crewmate:<id>` ([`super::scope::Scope::key`]).
    pub scope: String,
    pub text: String,
    pub source: Source,
    /// Copied from the task that wrote it; cleared only when the owner rewrites the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taint: Option<Taint>,
    pub confidence: Confidence,
    pub ts: u64,
    pub updated: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<u64>,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided: Option<Decided>,
    /// SHA-256 of the text: what the audit keeps of it.
    pub sha: String,
    /// Keys a later hostd adds: kept when this one rewrites the line.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Record {
    pub(crate) fn expired(&self, now: u64) -> bool {
        self.expires.is_some_and(|e| e <= now)
    }

    /// Counts toward the scope's limit: not retracted and not past its date.
    pub(crate) fn live(&self, now: u64) -> bool {
        self.status != Status::Retracted && !self.expired(now)
    }

    /// An agent may read it: active, not expired.
    pub(crate) fn readable(&self, now: u64) -> bool {
        self.status == Status::Active && !self.expired(now)
    }

    /// The record this one replaces (the writer said so); the older one is retracted with it, or when the owner approves it.
    pub(crate) fn supersedes(&self) -> Option<&str> {
        self.extra.get("supersedes").and_then(Value::as_str)
    }

    pub(crate) fn set_supersedes(&mut self, id: &str) {
        self.extra.insert("supersedes".into(), id.into());
    }

    /// The record that replaced this retracted one.
    pub(crate) fn set_superseded_by(&mut self, id: &str) {
        self.extra.insert("superseded_by".into(), id.into());
    }

    /// The records of its scope this one overlapped, when it was written or last changed (`conflict`): the owner's review
    /// item, open for as long as one of them is still read.
    pub(crate) fn conflicts(&self) -> Vec<&str> {
        self.extra
            .get("conflicts")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }

    pub(crate) fn set_conflicts(&mut self, ids: &[String]) {
        if ids.is_empty() {
            self.extra.remove("conflicts");
        } else {
            self.extra.insert("conflicts".into(), ids.into());
        }
    }

    /// The writing agent's crewmate, if an agent wrote it.
    pub(crate) fn writer(&self) -> Option<&str> {
        self.source.crewmate.as_deref()
    }

    /// What the owner reads: the record and whether its date has passed.
    pub(crate) fn view(&self, now: u64) -> Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        v["expired"] = Value::Bool(self.expired(now));
        v
    }
}

pub(crate) fn digest(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Why a text cannot be a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextError {
    Empty,
    /// Nothing is left of it once the secrets are replaced.
    OnlySecrets,
    TooLong,
}

impl TextError {
    /// What the audit says.
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Empty | Self::OnlySecrets => "empty",
            Self::TooLong => "too_long",
        }
    }

    pub(crate) fn message(self) -> String {
        match self {
            Self::Empty => "the text is empty".into(),
            Self::OnlySecrets => {
                "the text holds nothing but secrets, which are never stored".into()
            }
            Self::TooLong => format!(
                "the text is longer than {MAX_TEXT} bytes: say it in fewer words, one fact per record"
            ),
        }
    }
}

/// The text of a record from what a writer sent and `scrubbed`, that text with the writer's secrets replaced: one
/// plain string, line breaks as `\n`, no control characters, trimmed, at most [`MAX_TEXT`] **bytes** (a refusal, never a
/// cut: half a sentence is a different fact, and a cut inside a character is not text).
pub(crate) fn clean(scrubbed: &str) -> Result<String, TextError> {
    let text: String = crate::crew::triggers::normalize_lines(scrubbed)
        .chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return Err(TextError::Empty);
    }
    if without_secrets(text).trim().is_empty() {
        return Err(TextError::OnlySecrets);
    }
    if text.len() > MAX_TEXT {
        return Err(TextError::TooLong);
    }
    Ok(text.to_string())
}

/// `text` without its `[secret:NAME]` markers.
fn without_secrets(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("[secret:") {
        let Some(j) = rest[i..].find(']') else { break };
        out.push_str(&rest[..i]);
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out
}

/// The key two texts are the same fact by: lower case, one space between words.
pub(crate) fn same_fact_key(text: &str) -> String {
    text.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cleaned_and_capped_in_bytes() {
        assert_eq!(
            clean("  a\r\nb\u{2028}c\u{1b}[0m \t").unwrap(),
            "a\nb\nc [0m"
        );
        assert_eq!(clean(" \n "), Err(TextError::Empty));
        assert_eq!(
            clean("[secret:KEY] [secret:HOOK]"),
            Err(TextError::OnlySecrets)
        );
        assert!(clean("use [secret:KEY] to log in").is_ok());
        let fits = "\u{20ac}".repeat(MAX_TEXT / 3);
        assert_eq!(fits.len(), MAX_TEXT);
        assert_eq!(clean(&fits).unwrap(), fits);
        assert_eq!(clean(&format!("{fits}x")), Err(TextError::TooLong));
        // Characters under the cap, bytes over it.
        let over = "\u{20ac}".repeat(MAX_TEXT / 3 + 1);
        assert!(over.chars().count() < MAX_TEXT);
        assert_eq!(clean(&over), Err(TextError::TooLong));
    }

    #[test]
    fn a_record_keeps_the_keys_it_does_not_know() {
        let line = r#"{"v":1,"id":"a","rev":1,"scope":"crew","text":"t","source":{"kind":"owner"},"confidence":"medium","ts":1,"updated":1,"status":"active","sha":"x","goal":"g1"}"#;
        let r: Record = serde_json::from_str(line).unwrap();
        assert_eq!(r.extra["goal"], "g1");
        let back: Value = serde_json::to_value(&r).unwrap();
        assert_eq!(
            back["goal"], "g1",
            "a rewrite by this hostd keeps what a later one added"
        );
    }

    #[test]
    fn same_facts_ignore_case_and_spacing() {
        assert_eq!(same_fact_key("  Use   BUN "), same_fact_key("use bun"));
        assert_ne!(same_fact_key("use bun"), same_fact_key("use npm"));
    }
}
