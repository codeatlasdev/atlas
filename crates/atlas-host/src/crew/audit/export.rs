//! The signed export of the audit (R14): one text file an owner hands to a reviewer, who verifies it on another
//! machine with only the server's public key. The format and its verifier are `atlas_core::audit_chain`.
//!
//! What leaves is chosen by an allowlist, never a blocklist: a field a later item adds is private until someone
//! decides otherwise. By default no line carries its content: each is an `#elided` envelope with the chain's own
//! fields and the hash of the original line, so the chain still runs through it. `with_content` keeps the lines
//! verbatim, after a second check against the secrets that exist **now** (the write-time scrub only knew the ones that
//! existed then): a line that still holds one is elided and listed in the header.

use atlas_core::audit_chain::{
    self as ac, Chain, EXPORT_MAGIC, Elided, Header, LogHead, NS_EXPORT, NS_HEAD, ServerInfo,
    Window,
};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::Audit;
use super::redact;
use super::verify::LogInfo;

/// The fields an `#elided` envelope keeps. Everything else (prompts, tool input, errors, comments, paths, commands,
/// `from`/`to` of a settings change) stays on the server.
const ENVELOPE: &[&str] = &[
    "seq",
    "ts",
    "kind",
    "crewmate_id",
    "task_id",
    "actor",
    "decision",
    "source",
    "rule",
    "tool",
    "tool_name",
    "req",
    "device",
    "rail",
    "hash_bound",
    "action_hash",
    "result_digest",
    "is_error",
    "state",
    "field",
    "by",
    "name",
    "prev_hash",
    "sealed",
    "reason",
    "expected_seq",
    "expected_hash",
    "found_seq",
    "key_id",
    "node_id",
    "cmd",
];

/// What to export.
#[derive(Debug, Clone, Default)]
pub(crate) struct ExportOpts {
    /// Crewmate ids; `None` is every crewmate.
    pub crewmates: Option<Vec<String>>,
    pub crew: bool,
    pub mobile: bool,
    pub since: Option<u64>,
    pub until: Option<u64>,
    /// With content, only the lines of this task carry it.
    pub task: Option<String>,
    pub with_content: bool,
    pub archives: bool,
    pub host: String,
    pub atlas: String,
    pub isolated: bool,
}

/// A head the server vouches for: `crew_audit_head`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SignedHead {
    pub log: String,
    pub seq: u64,
    pub hash: String,
    pub ts: u64,
    pub key_id: String,
    pub sig: String,
}

/// The bytes a head signature covers.
pub(crate) fn head_payload(log: &str, seq: u64, hash: &str, ts: u64) -> String {
    format!("{NS_HEAD}\n{log}\n{seq}\n{hash}\n{ts}\n")
}

fn envelope(v: &Value, original: &str, why: &str) -> String {
    let mut m = Map::new();
    if let Some(obj) = v.as_object() {
        for (k, x) in obj {
            if ENVELOPE.contains(&k.as_str()) {
                m.insert(k.clone(), x.clone());
            }
        }
    }
    m.insert("elided".into(), why.into());
    m.insert("hash".into(), ac::hash_line(original).into());
    format!("#elided {}", Value::Object(m))
}

fn ts_of(line: &str) -> Option<u64> {
    serde_json::from_str::<Value>(line).ok()?["ts"].as_u64()
}

impl Audit {
    /// The head of the log at `path`, signed by the server's key.
    pub(crate) fn signed_head(
        &self,
        log: &LogInfo,
        ts: u64,
    ) -> std::io::Result<Option<SignedHead>> {
        let Some(h) = self.head(&log.path) else {
            return Ok(None);
        };
        let signer = self.signer()?;
        let sig = signer.sign(
            NS_HEAD,
            head_payload(&log.id, h.seq, &h.hash, ts).as_bytes(),
        )?;
        Ok(Some(SignedHead {
            log: log.id.clone(),
            seq: h.seq,
            hash: h.hash,
            ts,
            key_id: signer.key_id,
            sig,
        }))
    }

    /// The export file's text.
    pub(crate) fn export(&self, o: &ExportOpts) -> std::io::Result<String> {
        let signer = self.signer()?;
        let public = self.public_keys()?;
        // Every secret that exists now, for the logs that are not one crewmate's.
        let hook = redact::hook_token(&self.base);
        let all_secrets: Vec<(String, String)> = self
            .store
            .list_crewmates()
            .iter()
            .flat_map(|c| redact::secrets_of(&self.store, &c.id))
            .collect();
        let logs = self.logs(o.crewmates.as_deref(), o.crew, o.mobile);
        let mut heads: Vec<LogHead> = vec![];
        let mut elided: Vec<Elided> = vec![];
        let mut sections = String::new();
        for log in &logs {
            let secrets = match log.id.strip_prefix("crewmate:") {
                Some(id) => redact::secrets_of(&self.store, id),
                None => all_secrets.clone(),
            };
            let mut lines = self.lines_of(&log.path, o.archives);
            // A window is one contiguous range of the log.
            if o.since.is_some() || o.until.is_some() {
                let inside = |l: &String| {
                    ts_of(l).is_some_and(|t| {
                        o.since.is_none_or(|s| t >= s) && o.until.is_none_or(|u| t <= u)
                    })
                };
                let first = lines.iter().position(inside);
                let last = lines.iter().rposition(inside);
                lines = match (first, last) {
                    (Some(a), Some(b)) => lines[a..=b].to_vec(),
                    _ => vec![],
                };
            }
            let mut chain = Chain::new();
            let mut body = String::new();
            for line in &lines {
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(seq) = v["seq"].as_u64() else {
                    continue;
                };
                let content = o.with_content
                    && o.task
                        .as_deref()
                        .is_none_or(|t| v["task_id"].as_str() == Some(t));
                if content && !redact::holds_secret(&v, &secrets, &hook) {
                    chain.push(line);
                    body.push_str(line);
                } else {
                    let why = if content { "secret" } else { "envelope" };
                    if content {
                        elided.push(Elided {
                            log: log.id.clone(),
                            seq,
                            why: "secret".into(),
                        });
                    }
                    let env = envelope(&v, line, why);
                    chain.push_elided(&env["#elided ".len()..]);
                    body.push_str(&env);
                }
                body.push('\n');
            }
            let report = chain.finish();
            heads.push(LogHead {
                log: log.id.clone(),
                name: log.name.clone(),
                first_seq: report.first_seq,
                last_seq: report.last_seq,
                lines: report.lines,
                complete_from_start: report.complete_from_start,
                status: report.status,
                head: report.head.map(|h| h.hash),
            });
            sections.push_str(&format!("## log {}\n{body}", log.id));
        }
        let header = Header {
            created_at: jiff::Timestamp::now().to_string(),
            server: ServerInfo {
                host: o.host.clone(),
                atlas: o.atlas.clone(),
                key: public.public,
                key_id: public.key_id,
            },
            detail: if o.with_content {
                "content"
            } else {
                "envelope"
            }
            .into(),
            redaction: "exact-values".into(),
            window: Window {
                since: o.since,
                until: o.until,
                task: o.task.clone(),
            },
            logs: heads,
            elided,
            isolated: o.isolated,
        };
        let body = format!(
            "{EXPORT_MAGIC}\n{}\n{sections}## end\n",
            json!({ "header": header })
        );
        let sig = signer.sign(NS_EXPORT, body.as_bytes())?;
        Ok(format!("{body}{sig}"))
    }
}
