//! `crew_audit_verify`, `crew_audit_head` and `crew_audit_key` (cap `crew_audit_chain`, R14, #711): the tamper
//! evidence of the audit. Design: `docs/architecture/crew-autonomous-organizations/audit-chain.md`.
//!
//! Owner commands only: an agent must not read, verify or choose what to disclose from the record of itself
//! (`crew.audit.forbidden`). An export is not a command: it is a file transfer (`atlas crew audit export`).

use atlas_core::audit_chain::Pin;
use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::super::audit::LogInfo;
use super::super::store::now_s;
use crate::protocol::{Failure, HostCmd};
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

/// The most pins one request is answered for, and the most of one log: every pin costs the server a read of the log's
/// files, so a client asks in batches of this size (it holds one pin per log).
pub const MAX_PINS: usize = 64;
const MAX_PINS_PER_LOG: usize = 8;
/// The most logs a request takes the head of (a client asks for every log in one call, L6).
const MAX_LOGS: usize = 512;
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
        } => accept(
            &hub,
            &origin,
            &log,
            (seq, &hash),
            (new_seq, &new_hash),
            key_id.as_deref(),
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
    let mut seen = std::collections::HashSet::new();
    let mut per_log: std::collections::HashMap<&str, usize> = Default::default();
    let checked: Vec<Value> = pins
        .iter()
        .filter(|p| seen.insert((p.log.as_str(), p.seq)))
        .filter(|p| {
            let n = per_log.entry(p.log.as_str()).or_default();
            *n += 1;
            *n <= MAX_PINS_PER_LOG
        })
        .take(MAX_PINS)
        .map(|p| hub.crew.audit.pin_result(&known, p))
        .collect();
    Ok(json!({"heads": heads, "pins": checked}))
}

/// The owner accepted a history that no longer matched what their computer saw (or a changed signing key): one durable
/// line in the crew-wide log says who, which log, which pinned line and the head they accepted, so accepting never
/// erases the evidence. Only what is true is recorded: the log exists and the head they name is a line of it, the key
/// is the one the server signs with now, and no more than a person's handful a minute.
fn accept(
    hub: &Hub,
    origin: &str,
    log: &str,
    (seq, hash): (u64, &str),
    (new_seq, new_hash): (u64, &str),
    key_id: Option<&str>,
) -> Result<Value, Failure> {
    let hex64 = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let invalid =
        |what: &str| Failure::from(crate::protocol::invalid_argument("log", "invalid", what));
    {
        static RECENT: std::sync::Mutex<Vec<std::time::Instant>> =
            std::sync::Mutex::new(Vec::new());
        let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        recent.retain(|t| now.duration_since(*t) < std::time::Duration::from_secs(60));
        if recent.len() >= MAX_ACCEPTS_PER_MINUTE {
            return Err("too many accepts in a minute: wait and try again".into());
        }
        recent.push(now);
    }
    let by = super::super::actor::Actor::from_origin(origin).to_value();
    if let Some(key_id) = key_id {
        let current = hub
            .crew
            .audit
            .public_keys()
            .map_err(|e| Failure::Coded(key_unavailable(&e)))?
            .key_id;
        if key_id != current {
            return Err(invalid("not the key this server signs with"));
        }
        hub.crew.audit.record(
            None,
            "audit_key_accepted",
            json!({"by": by, "key_id": key_id}),
        );
        return Ok(json!({}));
    }
    if !hex64(hash) || !hex64(new_hash) {
        return Err(invalid("two SHA-256 hashes"));
    }
    // A log that is gone (a deleted crewmate) can be accepted by name: there is nothing of it to check. One the server
    // has must hold the head the owner names.
    let known = hub.crew.audit.logs(None, true, true);
    if let Some(l) = known.iter().find(|l| l.id == log) {
        let head = Pin {
            log: log.to_string(),
            seq: new_seq,
            hash: new_hash.to_string(),
        };
        if hub.crew.audit.pin_status(&l.path, &head) != atlas_core::audit_chain::PinStatus::Ok {
            return Err(invalid("not a line of that log"));
        }
    } else if log.len() > 100 {
        return Err(invalid("a log name"));
    }
    hub.crew.audit.record(
        None,
        "audit_history_accepted",
        json!({
            "by": by,
            "log": log, "pinned_seq": seq, "pinned_hash": hash,
            "new_head": {"seq": new_seq, "hash": new_hash},
        }),
    );
    Ok(json!({}))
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
