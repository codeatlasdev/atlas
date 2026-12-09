//! `crew_audit_verify`, `crew_audit_head` and `crew_audit_key` (cap `crew_audit_chain`, R14, #711): the tamper
//! evidence of the audit. Design: `docs/architecture/crew-autonomous-organizations/audit-chain.md`.
//!
//! Owner commands only: an agent must not read, verify or choose what to disclose from the record of itself
//! (`crew.audit.forbidden`). An export is not a command: it is a file transfer (`atlas crew audit export`).

use atlas_core::audit_chain::{Pin, PinStatus};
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

/// The log named by `id` (`crew`, `mobile`, `crewmate:<id>`), when this server has it.
fn log_of(hub: &Hub, id: &str) -> Option<LogInfo> {
    let all = hub.crew.audit.logs(None, true, true);
    all.into_iter().find(|l| l.id == id)
}

pub(crate) fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.crew_host {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    if origin.starts_with("crewmate:") {
        return Err(forbidden().into());
    }
    match cmd {
        HostCmd::CrewAuditVerify { id, archives } => verify(hub, id.as_deref(), archives),
        HostCmd::CrewAuditHead { logs, pins } => head(hub, &logs, &pins),
        HostCmd::CrewAuditKey {} => key(hub),
        _ => Err("not an audit chain command".into()),
    }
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

fn head(hub: &Hub, logs: &[String], pins: &[Pin]) -> Result<Value, Failure> {
    let ts = now_s();
    let wanted: Vec<String> = if logs.is_empty() {
        vec!["crew".into()]
    } else {
        logs.to_vec()
    };
    let mut heads = vec![];
    for id in &wanted {
        let Some(log) = log_of(hub, id) else {
            continue;
        };
        if let Some(h) = hub
            .crew
            .audit
            .signed_head(&log, ts)
            .map_err(|e| Failure::Coded(key_unavailable(&e)))?
        {
            heads.push(h);
        }
    }
    let checked: Vec<Value> = pins
        .iter()
        .take(64)
        .map(|p| {
            let status = match log_of(hub, &p.log) {
                Some(l) => hub.crew.audit.pin_status(&l.path, p),
                None => PinStatus::NoLog,
            };
            json!({"log": p.log, "seq": p.seq, "status": status})
        })
        .collect();
    Ok(json!({"heads": heads, "pins": checked}))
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
