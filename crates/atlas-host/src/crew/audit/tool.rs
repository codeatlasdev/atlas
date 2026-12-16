//! `atlas hostd --audit-tool`: what `atlas crew audit verify|export|key` runs on the server, as the crew user, over the
//! same files the daemon uses (so it works with hostd stopped). One request on stdin as JSON, the answer on stdout:
//! a JSON object for `verify` and `key`, the export file's text for `export`.

use std::path::Path;

use anyhow::Result;
use atlas_core::audit_chain::Pin;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Audit;
use super::export::ExportOpts;
use crate::crew::store::now_s;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Verify {
        /// Crewmate ids; none is every crewmate.
        #[serde(default)]
        crewmates: Option<Vec<String>>,
        #[serde(default = "yes")]
        crew: bool,
        #[serde(default = "yes")]
        mobile: bool,
        #[serde(default)]
        archives: bool,
        #[serde(default)]
        pins: Vec<Pin>,
    },
    Export {
        #[serde(default)]
        crewmates: Option<Vec<String>>,
        #[serde(default = "yes")]
        crew: bool,
        #[serde(default = "yes")]
        mobile: bool,
        #[serde(default)]
        since: Option<u64>,
        #[serde(default)]
        until: Option<u64>,
        #[serde(default)]
        task: Option<String>,
        #[serde(default)]
        with_content: bool,
        #[serde(default)]
        archives: bool,
    },
    Key {
        #[serde(default)]
        rotate: bool,
    },
    /// The next page of the proof of pins (a client asks again from the last line of a page).
    Proof {
        #[serde(default)]
        pins: Vec<Pin>,
    },
    /// The owner accepted a history (`log`, the pinned line, the head) or a signing key (`key_id`) at this machine.
    Accept {
        #[serde(default)]
        log: String,
        #[serde(default)]
        seq: u64,
        #[serde(default)]
        hash: String,
        #[serde(default)]
        new_seq: u64,
        #[serde(default)]
        new_hash: String,
        #[serde(default)]
        key_id: Option<String>,
        /// `contradicted` with `line_seq`/`line_hash`: see `HostCmd::CrewAuditAccept`.
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        line_seq: Option<u64>,
        #[serde(default)]
        line_hash: Option<String>,
    },
}

fn yes() -> bool {
    true
}

/// Whether every crewmate of this machine runs as its own user (the audit key is out of a crewmate's reach).
fn isolated_here() -> bool {
    matches!(
        crate::crew::spawn::layout::Setup::detect(),
        crate::crew::spawn::layout::Detected::On(_)
    )
}

/// Run one request against the hostd dir `dir`.
pub fn run(dir: &Path, request: &str) -> Result<String> {
    let audit = Audit::new(dir);
    match serde_json::from_str::<Request>(request)? {
        Request::Verify {
            crewmates,
            crew,
            mobile,
            archives,
            pins,
        } => {
            let logs = audit.logs(crewmates.as_deref(), crew, mobile);
            let reports: Vec<Value> = logs
                .iter()
                .map(|l| json!({"log": l.id, "name": l.name, "report": audit.verify(&l.path, archives)}))
                .collect();
            let ts = now_s();
            // The head of every log asked about and of every log a pin is held for: a pin with no head is a change.
            let mut heads = vec![];
            for l in audit.logs(None, true, true) {
                if (logs.iter().any(|x| x.id == l.id) || pins.iter().any(|p| p.log == l.id))
                    && let Some(h) = audit.signed_head(&l, ts)?
                {
                    heads.push(h);
                }
            }
            let all = audit.logs(None, true, true);
            let checked = audit.pin_results(&all, &pins);
            let key = audit.public_keys()?;
            Ok(json!({
                "logs": reports,
                "heads": heads,
                "pins": checked,
                "key_id": key.key_id,
                "isolated": isolated_here(),
            })
            .to_string())
        }
        Request::Proof { pins } => {
            // Heads first, then the lines: the lines reach at least the head (the client reads up to it).
            let all = audit.logs(None, true, true);
            let ts = now_s();
            let mut heads = vec![];
            for l in &all {
                if pins.iter().any(|p| p.log == l.id)
                    && let Some(h) = audit.signed_head(l, ts)?
                {
                    heads.push(h);
                }
            }
            Ok(
                json!({"heads": heads, "pins": audit.pin_results(&all, &pins),
                      "key_id": audit.public_keys()?.key_id})
                .to_string(),
            )
        }
        Request::Accept {
            log,
            seq,
            hash,
            new_seq,
            new_hash,
            key_id,
            reason,
            line_seq,
            line_hash,
        } => {
            let by = crate::crew::actor::Actor::from_origin("cli").to_value();
            let done = match (reason.as_deref(), line_seq, line_hash.as_deref()) {
                (None, ..) => audit.accept(
                    by,
                    &log,
                    (seq, &hash),
                    (new_seq, &new_hash),
                    key_id.as_deref(),
                ),
                (Some("contradicted"), Some(s), Some(h)) => {
                    audit.accept_contradicted(by, &log, (seq, &hash), (s, h))
                }
                _ => {
                    // i18n-ignore: tool protocol error
                    return Err(anyhow::anyhow!("contradicted needs line_seq and line_hash"));
                }
            };
            match done {
                Ok(()) => Ok(json!({}).to_string()),
                Err(super::Refused::Key(e)) => Err(e.into()),
                Err(super::Refused::Invalid(what)) => Err(anyhow::anyhow!(what)),
            }
        }
        Request::Export {
            crewmates,
            crew,
            mobile,
            since,
            until,
            task,
            with_content,
            archives,
        } => audit
            .export(&ExportOpts {
                crewmates,
                crew,
                mobile,
                since,
                until,
                task,
                with_content,
                archives,
                host: atlas_core::sys::hostname().unwrap_or_default(),
                atlas: env!("CARGO_PKG_VERSION").to_string(),
                isolated: isolated_here(),
            })
            .map_err(Into::into),
        Request::Key { rotate } => {
            let k = if rotate {
                audit.rotate_key()?
            } else {
                audit.public_keys()?
            };
            let mut v = serde_json::to_value(k)?;
            v["isolated"] = json!(isolated_here());
            Ok(v.to_string())
        }
    }
}
