//! What an `agui` crewmate is made of, in files of its own (never fields of `crewmate.json`: a rolled-back hostd
//! rewrites that file and would drop them): the agent's address (`agui-engine.json`), the conversation hostd keeps
//! for it (`agui-thread.json`) and how its last run went (`agui-status.json`). All under `<crew>/<id>/`, hostd's, 0600.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::types::{Message, ResumeEntry};
use crate::paths;

pub(crate) const ENGINE_FILE: &str = "agui-engine.json";
pub(crate) const THREAD_FILE: &str = "agui-thread.json";
pub(crate) const STATUS_FILE: &str = "agui-status.json";

pub(crate) const DEFAULT_HISTORY_BYTES: usize = 256 * 1024;
pub(crate) const DEFAULT_STATE_BYTES: usize = 64 * 1024;
pub(crate) const DEFAULT_IDLE_SECS: u64 = 120;

/// Which frontend tools hostd offers the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Tools {
    /// The tools hostd runs itself (`mcp::FRONTEND`).
    Atlas,
    None,
}

/// The header that carries the agent's credential, and the crewmate secret it is read from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Auth {
    /// `Authorization`, `X-Api-Key`...
    pub header: String,
    /// Put before the secret (`Bearer`); absent: the secret alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    /// The name of a crewmate secret (`secrets.json`). Never the value.
    pub secret: String,
}

fn version() -> u32 {
    1
}
fn tools() -> Tools {
    Tools::Atlas
}
fn history() -> usize {
    DEFAULT_HISTORY_BYTES
}
fn state() -> usize {
    DEFAULT_STATE_BYTES
}
fn idle() -> u64 {
    DEFAULT_IDLE_SECS
}

/// `agui-engine.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Config {
    #[serde(default = "version")]
    pub version: u32,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(default = "tools")]
    pub tools: Tools,
    #[serde(default = "history")]
    pub max_history_bytes: usize,
    #[serde(default = "state")]
    pub state_bytes: usize,
    #[serde(default = "idle")]
    pub idle_secs: u64,
}

impl Config {
    pub(crate) fn new(url: String) -> Self {
        Self {
            version: 1,
            url,
            auth: None,
            tools: Tools::Atlas,
            max_history_bytes: DEFAULT_HISTORY_BYTES,
            state_bytes: DEFAULT_STATE_BYTES,
            idle_secs: DEFAULT_IDLE_SECS,
        }
    }

    /// The host of the URL: what a card shows as the place an answer goes to.
    pub(crate) fn host(&self) -> String {
        url::Url::parse(&self.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default()
    }

    /// Check every field; `own_ports` are hostd's own loopback ports (its hook port, the AG-UI listener's), which an
    /// agent address must not be.
    pub(crate) fn validate(&self, own_ports: &[u16]) -> Result<(), String> {
        check_url(&self.url, own_ports)?;
        if let Some(a) = &self.auth {
            let token = |s: &str| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            };
            if !token(&a.header) {
                return Err("auth.header must be a header name".into());
            }
            if !token(&a.secret) {
                return Err("auth.secret must name a crewmate secret".into());
            }
            if a.scheme.as_deref().is_some_and(|s| !token(s)) {
                return Err("auth.scheme must be one word".into());
            }
        }
        if !(16 * 1024..=4 * 1024 * 1024).contains(&self.max_history_bytes) {
            return Err("max_history_bytes must be between 16 KiB and 4 MiB".into());
        }
        if !(1024..=1024 * 1024).contains(&self.state_bytes) {
            return Err("state_bytes must be between 1 KiB and 1 MiB".into());
        }
        if !(10..=3600).contains(&self.idle_secs) {
            return Err("idle_secs must be between 10 and 3600".into());
        }
        Ok(())
    }
}

/// Whether an address the agent's name resolved to (or a literal one) is not an agent: link-local (the metadata
/// service) or unspecified, an IPv4 address inside an IPv6 one counted as the IPv4 address it is.
pub(crate) fn ip_refused(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(a) => a.is_link_local() || a.is_unspecified(),
        std::net::IpAddr::V6(a) => (a.segments()[0] & 0xffc0) == 0xfe80 || a.is_unspecified(),
    }
}

/// An agent address: `https`, or `http` for a loopback host (a local LangGraph or Mastra agent); no credentials in
/// it, nothing that is not a name or an address, never a link-local or metadata address, never one of hostd's own
/// ports (`own_ports`: its hook port and the AG-UI listener's).
pub(crate) fn check_url(raw: &str, own_ports: &[u16]) -> Result<(), String> {
    if raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("the address has a space or a control character".into());
    }
    let u = url::Url::parse(raw).map_err(|_| "the address is not a URL".to_string())?;
    if !u.username().is_empty() || u.password().is_some() {
        return Err("the address must not carry a user name or password".into());
    }
    let host = u.host().ok_or("the address has no host")?;
    let ip = match &host {
        url::Host::Domain(_) => None,
        url::Host::Ipv4(a) => Some(std::net::IpAddr::V4(*a)),
        url::Host::Ipv6(a) => Some(std::net::IpAddr::V6(*a)),
    };
    let loopback = match &host {
        url::Host::Domain(d) => d.eq_ignore_ascii_case("localhost"),
        _ => ip.is_some_and(|a| a.to_canonical().is_loopback()),
    };
    match u.scheme() {
        "https" => {}
        "http" if loopback => {}
        "http" => return Err("an http address is allowed for a loopback host only".into()),
        _ => return Err("the address must be https".into()),
    }
    if ip.is_some_and(ip_refused) {
        return Err("a link-local or unspecified address is not an agent".into());
    }
    if loopback
        && u.port_or_known_default()
            .is_some_and(|p| p != 0 && own_ports.contains(&p))
    {
        return Err("that port is hostd's own".into());
    }
    Ok(())
}

pub(crate) fn load_config(dir: &Path) -> Result<Config, String> {
    let raw = std::fs::read(dir.join(ENGINE_FILE)).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            "this crewmate has no AG-UI agent set: crew_agui_engine_set names its address"
                .to_string()
        } else {
            format!("{ENGINE_FILE}: {e}")
        }
    })?;
    serde_json::from_slice(&raw).map_err(|e| format!("{ENGINE_FILE}: {e}"))
}

pub(crate) fn save_config(dir: &Path, c: &Config) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let data =
        serde_json::to_vec_pretty(c).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    paths::write_private(&dir.join(ENGINE_FILE), &data)
}

/// An interrupt the remote raised and a person has not finished answering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Open {
    pub id: String,
    pub reason: String,
    /// What the card asks: the interrupt's message, else its reason.
    pub question: String,
    /// The card's options for a `choose`; empty for an `input`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
    /// The resume payload once answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Value>,
    /// The tool call the interrupt is about, when the agent names one: an interrupt about a call is an approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}

impl Open {
    /// Whether a token may answer the interrupt. Only a plain question: anything that is, or may be, an approval of a
    /// call is the owner's alone, and in doubt it is an approval. It is one when the agent names a tool call, says
    /// approval, permission or confirmation in its reason, or offers nothing but a yes and a no in any wording.
    pub(crate) fn is_approval(&self) -> bool {
        const VOCABULARY: &[&str] = &[
            "approve", "reject", "accept", "ignore", "yes", "no", "allow", "deny", "confirm",
            "cancel", "proceed", "stop", "ok", "continue", "abort", "skip", "run", "decline",
        ];
        let reason = self.reason.to_ascii_lowercase();
        super::engine::is_approval(&self.options)
            || self.tool.is_some()
            || ["approv", "permission", "confirm", "authoriz", "consent"]
                .iter()
                .any(|w| reason.contains(w))
            || (!self.options.is_empty()
                && self
                    .options
                    .iter()
                    .all(|o| VOCABULARY.contains(&o.trim().to_ascii_lowercase().as_str())))
    }
}

/// The conversation hostd keeps for one `agui` crewmate: it owns the thread, the agent sees what hostd sends.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Thread {
    pub thread_id: String,
    /// The retained history, oldest first, whole turns.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// The agent's shared state, as its snapshots and deltas left it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    /// Interrupts the last run left open, with the answers given so far.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<Open>,
    /// The task that run belonged to, and how many runs that task has made (the run id's suffix).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default)]
    pub runs: u32,
}

impl Thread {
    pub(crate) fn load(dir: &Path, crewmate_id: &str) -> Self {
        let mut t: Thread = std::fs::read(dir.join(THREAD_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if t.thread_id.is_empty() {
            t.thread_id = format!("crewmate:{crewmate_id}");
        }
        t
    }

    pub(crate) fn save(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let data =
            serde_json::to_vec(self).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&dir.join(THREAD_FILE), &data)
    }

    /// Whether a token may answer the card a task is parked on: the interrupt the card was made from is the first of
    /// the thread's open ones, and it is a plain question. No record of it is a refusal.
    pub(crate) fn token_may_answer(&self, task_id: &str) -> bool {
        self.task.as_deref() == Some(task_id)
            && self
                .open
                .iter()
                .find(|o| o.answer.is_none())
                .is_some_and(|o| !o.is_approval())
    }

    /// The resume entries that cover every open interrupt: answered ones resolved, the rest abandoned.
    pub(crate) fn resume_entries(&self) -> Vec<ResumeEntry> {
        use super::types::ResumeStatus;
        self.open
            .iter()
            .map(|o| ResumeEntry {
                interrupt_id: o.id.clone(),
                status: if o.answer.is_some() {
                    ResumeStatus::Resolved
                } else {
                    ResumeStatus::Cancelled
                },
                payload: o.answer.clone(),
                metadata: None,
            })
            .collect()
    }

    /// Drop the oldest whole turns (from one user message to the next) until the history fits `max_bytes`; never the
    /// newest turn.
    pub(crate) fn trim(&mut self, max_bytes: usize) {
        loop {
            let size = serde_json::to_vec(&self.messages).map_or(0, |v| v.len());
            if size <= max_bytes {
                return;
            }
            let starts: Vec<usize> = self
                .messages
                .iter()
                .enumerate()
                .filter(|(_, m)| matches!(m, Message::User { .. }))
                .map(|(i, _)| i)
                .collect();
            // The second user message begins the second turn: everything before it is the oldest turn.
            let Some(&cut) = starts.get(1) else {
                return;
            };
            self.messages.drain(..cut);
        }
    }
}

/// How the last run went, for the clients that show the remote agent (`crew_agui_engine_get`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Status {
    pub at: u64,
    pub ok: bool,
    /// A short stable word: `ok`, `interrupt`, `protocol`, `truncated`, `unreachable`, `error`, `refused`.
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The value of the crewmate's own secret `name` (its `secrets.json`): the only place the agent's credential comes from. A
/// group's secret, an agent-env provider key or any other variable of the run is not one an address can be told to
/// send.
pub(crate) fn own_secret(dir: &Path, name: &str) -> Option<String> {
    let all: std::collections::BTreeMap<String, String> =
        serde_json::from_slice(&std::fs::read(dir.join("secrets.json")).ok()?).ok()?;
    all.get(name).filter(|v| !v.is_empty()).cloned()
}

pub(crate) fn load_status(dir: &Path) -> Option<Status> {
    serde_json::from_slice(&std::fs::read(dir.join(STATUS_FILE)).ok()?).ok()
}

pub(crate) fn save_status(dir: &Path, s: &Status) {
    if let Ok(data) = serde_json::to_vec(s) {
        let _ = paths::write_private(&dir.join(STATUS_FILE), &data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_https_or_loopback_http_and_never_hostds_own_or_link_local() {
        for ok in [
            "https://agents.example.com/support",
            "http://127.0.0.1:8000/agent",
            "http://localhost:3000/agui",
            "http://[::1]:9000/",
        ] {
            assert!(check_url(ok, &[4747, 4780]).is_ok(), "{ok}");
        }
        for (bad, why) in [
            ("http://agents.example.com/a", "http"),
            ("ftp://x/a", "https"),
            ("https://user:pw@example.com/", "user"),
            ("https://169.254.169.254/latest", "link-local"),
            ("http://127.0.0.1:4747/hook", "own"),
            ("http://127.0.0.1:4780/agui/crewmates/x", "own"),
            ("https://[::ffff:169.254.169.254]/latest", "link-local"),
            ("http://[::ffff:127.0.0.1]:4747/hook", "own"),
            ("https://0.0.0.0/x", "link-local"),
            ("https://exa mple.com/", "space"),
            ("not a url", "space"),
        ] {
            let e = check_url(bad, &[4747, 4780]).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    // What a name resolves to is checked when the request is made, not only when the address was set: a name can be
    // made to point at the metadata service later (DNS rebinding), and an IPv4 address inside an IPv6 one is the IPv4
    // address.
    #[test]
    fn a_resolved_address_that_is_link_local_or_unspecified_is_refused_whatever_its_form() {
        for bad in [
            "169.254.169.254",
            "::ffff:169.254.169.254",
            "fe80::1",
            "0.0.0.0",
            "::",
        ] {
            let ip: std::net::IpAddr = bad.parse().unwrap();
            assert!(ip_refused(ip), "{bad}");
        }
        for ok in [
            "93.184.216.34",
            "10.0.0.5",
            "192.168.1.9",
            "127.0.0.1",
            "::1",
            "2606:2800:220:1::1",
        ] {
            let ip: std::net::IpAddr = ok.parse().unwrap();
            assert!(!ip_refused(ip), "{ok}");
        }
    }

    #[test]
    fn history_drops_whole_oldest_turns_and_keeps_the_newest() {
        let user = |i: usize| Message::User {
            id: format!("u{i}"),
            content: super::super::types::Content::Text("x".repeat(400)),
            name: None,
        };
        let asst = |i: usize| Message::Assistant {
            id: format!("a{i}"),
            content: Some("y".repeat(400)),
            name: None,
            tool_calls: None,
        };
        let mut t = Thread {
            messages: vec![user(1), asst(1), user(2), asst(2), user(3), asst(3)],
            ..Default::default()
        };
        t.trim(2000);
        let ids: Vec<&str> = t.messages.iter().map(|m| m.id()).collect();
        assert_eq!(ids, ["u2", "a2", "u3", "a3"]);
        // A single turn bigger than the limit is kept: the newest turn is never cut.
        t.trim(10);
        assert_eq!(t.messages.last().unwrap().id(), "a3");
        assert!(t.messages.len() >= 2);
    }

    #[test]
    fn resume_covers_every_open_interrupt_answered_or_abandoned() {
        let open = |id: &str, a: Option<Value>| Open {
            id: id.into(),
            reason: "r".into(),
            question: "q".into(),
            options: vec![],
            schema: None,
            answer: a,
            tool: None,
        };
        let t = Thread {
            open: vec![open("i1", Some(Value::Bool(true))), open("i2", None)],
            ..Default::default()
        };
        let e = t.resume_entries();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].status, super::super::types::ResumeStatus::Resolved);
        assert_eq!(e[0].payload, Some(Value::Bool(true)));
        assert_eq!(e[1].status, super::super::types::ResumeStatus::Cancelled);
        assert_eq!(e[1].payload, None);
    }
}
