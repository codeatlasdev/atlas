//! `crew_audit_verify`, `crew_audit_head` and `crew_audit_key` (cap `crew_audit_chain`, R14, #711): the tamper
//! evidence of the audit. Design: `docs/architecture/crew-autonomous-organizations/audit-chain.md`.
//!
//! Owner commands only: an agent must not read, verify or choose what to disclose from the record of itself
//! (`crew.audit.forbidden`). An export is not a command: it is a file transfer (`atlas crew audit export`).

use atlas_core::audit_chain::Pin;
use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::super::audit::{LogInfo, Refused};
use super::super::store::now_s;
use crate::protocol::{AcceptedLine, Failure, HostCmd, MAX_ACCEPTED_LINES};
use crate::server::Hub;

pub const FORBIDDEN: &str = "crew.audit.forbidden";
pub const KEY_UNAVAILABLE: &str = "crew.audit.key_unavailable";

pub(crate) fn forbidden() -> Coded {
    Coded::new(
        FORBIDDEN,
        json!({}),
        "only the owner can read the audit chain",
    )
}

pub(crate) fn key_unavailable(e: &std::io::Error) -> Coded {
    Coded::new(
        KEY_UNAVAILABLE,
        json!({}),
        format!("the audit key cannot be read or written: {e}"),
    )
}

/// Whether a crewmate that runs as the crew user exists: it can read the key (as it can `hostd.token`).
fn keys_exposed(hub: &Hub) -> bool {
    hub.crew.store.isolation().is_none() && !hub.crew.store.list_crewmates().is_empty()
}

/// The most logs a request takes the head of (a client asks for every log in one call, L6).
const MAX_LOGS: usize = 512;
/// What an accept is for.
enum Reason {
    /// A history or a key that no longer matched a pin.
    History,
    /// `crewmate_deleted` lines for crewmates whose logs are still there.
    Contradicted(Vec<AcceptedLine>),
}

impl Reason {
    fn parse(reason: Option<&str>, lines: Vec<AcceptedLine>) -> Result<Self, Failure> {
        match reason {
            None if lines.is_empty() => Ok(Self::History),
            Some("contradicted") if !lines.is_empty() && lines.len() <= MAX_ACCEPTED_LINES => {
                Ok(Self::Contradicted(lines))
            }
            _ => Err(crate::protocol::invalid_argument(
                "reason",
                "invalid",
                "contradicted takes one to 100 lines",
            )
            .into()),
        }
    }
}

/// The owner accepts by hand: more than this in a minute is a script, not a person.
const MAX_ACCEPTS_PER_MINUTE: usize = 10;

/// The three commands. They read files (up to the retained 5 MiB of each log, more with archives), so the work runs on
/// a blocking thread, never on the async worker that serves every other client.
pub(crate) async fn handle(
    hub: &std::sync::Arc<Hub>,
    cmd: HostCmd,
    origin: &str,
) -> Result<Value, Failure> {
    if !hub.crew_host {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    if origin.starts_with("crewmate:") {
        return Err(forbidden().into());
    }
    let (hub, origin) = (hub.clone(), origin.to_string());
    tokio::task::spawn_blocking(move || match cmd {
        HostCmd::CrewAuditVerify { id, archives } => verify(&hub, id.as_deref(), archives),
        HostCmd::CrewAuditHead { logs, pins, all } => head(&hub, &logs, &pins, all),
        HostCmd::CrewAuditAccept {
            log,
            seq,
            hash,
            new_seq,
            new_hash,
            key_id,
            reason,
            lines,
        } => accept(
            &hub,
            &origin,
            &log,
            (seq, &hash),
            (new_seq, &new_hash),
            key_id.as_deref(),
            Reason::parse(reason.as_deref(), lines)?,
        ),
        HostCmd::CrewAuditKey {} => key(&hub),
        _ => Err("not an audit chain command".into()),
    })
    .await
    .map_err(|e| Failure::Text(format!("audit task failed: {e}")))?
}

fn verify(hub: &Hub, id: Option<&str>, archives: bool) -> Result<Value, Failure> {
    let ids: Option<Vec<String>> = id.map(|i| vec![i.to_string()]);
    if let Some(i) = id
        && hub.crew.store.load_crewmate(i).is_err()
    {
        return Err(crate::protocol::invalid_argument(
            "id",
            "unknown",
            "not a crewmate of this crew",
        )
        .into());
    }
    let logs = hub
        .crew
        .audit
        .logs(ids.as_deref(), id.is_none(), id.is_none());
    let out: Vec<Value> = logs
        .iter()
        .map(|l| {
            let report = hub.crew.audit.verify(&l.path, archives);
            json!({"log": l.id, "name": l.name, "report": report})
        })
        .collect();
    Ok(
        json!({"logs": out, "isolated": hub.crew.store.isolation().is_some(), "keys_exposed": keys_exposed(hub)}),
    )
}

/// Signed heads, and for every pin the client holds: the server's verdict **and the raw lines from the pinned `seq` to
/// the head**, so the client decides by itself (`atlas_core::audit_chain::check_proof`) and never has to believe the
/// verdict. `all` asks for every log's head (a client pins them all in one call).
fn head(hub: &Hub, logs: &[String], pins: &[Pin], all: bool) -> Result<Value, Failure> {
    let ts = now_s();
    let known = hub.crew.audit.logs(None, true, true);
    let wanted: Vec<&LogInfo> = if all {
        known.iter().take(MAX_LOGS).collect()
    } else if logs.is_empty() {
        known.iter().filter(|l| l.id == "crew").collect()
    } else {
        let mut seen = std::collections::HashSet::new();
        logs.iter()
            .filter(|id| seen.insert(id.as_str()))
            .take(MAX_LOGS)
            .filter_map(|id| known.iter().find(|l| &l.id == id))
            .collect()
    };
    let mut heads = vec![];
    for log in wanted {
        if let Some(h) = hub
            .crew
            .audit
            .signed_head(log, ts)
            .map_err(|e| Failure::Coded(key_unavailable(&e)))?
        {
            heads.push(h);
        }
    }
    let checked = hub.crew.audit.pin_results(&known, pins);
    Ok(json!({"heads": heads, "pins": checked}))
}

/// The owner accepted a history (or a changed signing key): `Audit::accept` records it if it is true, and no more than a
/// person's handful a minute are taken.
fn accept(
    hub: &Hub,
    origin: &str,
    log: &str,
    pinned: (u64, &str),
    new: (u64, &str),
    key_id: Option<&str>,
    reason: Reason,
) -> Result<Value, Failure> {
    {
        // Per origin: a phone or a stray connection cannot use up what the owner's own computer is allowed.
        static RECENT: std::sync::Mutex<Vec<(String, std::time::Instant)>> =
            std::sync::Mutex::new(Vec::new());
        let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        recent.retain(|(_, t)| now.duration_since(*t) < std::time::Duration::from_secs(60));
        if recent.iter().filter(|(o, _)| o == origin).count() >= MAX_ACCEPTS_PER_MINUTE {
            return Err("too many accepts in a minute: wait and try again".into());
        }
        recent.push((origin.to_string(), now));
    }
    let by = super::super::actor::Actor::from_origin(origin).to_value();
    let done = match reason {
        Reason::History => hub.crew.audit.accept(by, log, pinned, new, key_id),
        // Each line on its own: the pin the owner holds is both the old and the new head, nothing of a log's history is
        // replaced, and one the server refuses does not stop the others.
        Reason::Contradicted(lines) => {
            let items: Vec<_> = lines
                .iter()
                .map(|l| {
                    (
                        l.log.as_str(),
                        (l.seq, l.hash.as_str()),
                        (l.line_seq, l.line_hash.as_str()),
                    )
                })
                .collect();
            let refused: Vec<Value> = hub
                .crew
                .audit
                .accept_contradicted_many(&by, &items)
                .into_iter()
                .enumerate()
                .filter_map(|(index, r)| match r {
                    Ok(()) => None,
                    Err(Refused::Key(e)) => Some(json!({"index": index, "error": e.to_string()})),
                    Err(Refused::Invalid(what)) => Some(json!({"index": index, "error": what})),
                })
                .collect();
            return Ok(json!({"refused": refused}));
        }
    };
    match done {
        Ok(()) => Ok(json!({})),
        Err(Refused::Key(e)) => Err(Failure::Coded(key_unavailable(&e))),
        Err(Refused::Invalid(what)) => {
            Err(crate::protocol::invalid_argument("log", "invalid", what).into())
        }
    }
}

fn key(hub: &Hub) -> Result<Value, Failure> {
    let k = hub
        .crew
        .audit
        .public_keys()
        .map_err(|e| Failure::Coded(key_unavailable(&e)))?;
    let mut v = serde_json::to_value(k).unwrap_or_default();
    v["keys_exposed"] = json!(keys_exposed(hub));
    Ok(v)
}
