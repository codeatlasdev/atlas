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

/// The most pins and logs one request is answered for (a phone asks for every log in one call, L6).
const MAX_PINS: usize = 512;
const MAX_LOGS: usize = 512;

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
        } => accept(&hub, &origin, &log, seq, &hash, new_seq, &new_hash),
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
    let checked: Vec<Value> = pins
        .iter()
        .filter(|p| seen.insert((p.log.clone(), p.seq)))
        .take(MAX_PINS)
        .map(|p| hub.crew.audit.pin_result(&known, p))
        .collect();
    Ok(json!({"heads": heads, "pins": checked}))
}

/// The owner accepted a history that no longer matched what their computer saw: one durable line in the crew-wide log
/// says who, which log, which pinned line and the head they accepted, so accepting never erases the evidence.
fn accept(
    hub: &Hub,
    origin: &str,
    log: &str,
    seq: u64,
    hash: &str,
    new_seq: u64,
    new_hash: &str,
) -> Result<Value, Failure> {
    let hex64 = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex64(hash) || !hex64(new_hash) || log.len() > 100 {
        return Err(crate::protocol::invalid_argument(
            "hash",
            "invalid",
            "a log name and two SHA-256 hashes",
        )
        .into());
    }
    hub.crew.audit.record(
        None,
        "audit_history_accepted",
        json!({
            "by": super::super::actor::Actor::from_origin(origin).to_value(),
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
