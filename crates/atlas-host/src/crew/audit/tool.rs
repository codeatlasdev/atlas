//! `atlas hostd --audit-tool`: what `atlas crew audit verify|export|key` runs on the server, as the crew user, over the
//! same files the daemon uses (so it works with hostd stopped). One request on stdin as JSON, the answer on stdout:
//! a JSON object for `verify` and `key`, the export file's text for `export`.

use std::path::Path;

use anyhow::Result;
use atlas_core::audit_chain::{Pin, PinStatus};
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
            let mut heads = vec![];
            for l in &logs {
                if let Some(h) = audit.signed_head(l, ts)? {
                    heads.push(h);
                }
            }
            let all = audit.logs(None, true, true);
            let checked: Vec<Value> = pins
                .iter()
                .map(|p| {
                    let st = match all.iter().find(|l| l.id == p.log) {
                        Some(l) => audit.pin_status(&l.path, p),
                        None => PinStatus::NoLog,
                    };
                    json!({"log": p.log, "seq": p.seq, "status": st})
                })
                .collect();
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
