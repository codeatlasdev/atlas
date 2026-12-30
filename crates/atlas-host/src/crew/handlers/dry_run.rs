//! `crew_dry_run`, `crew_replays` and `crewmate_recording_set` (R11, #708): the owner rehearses a change against a recorded
//! task or a timeline of events (`crew::dry_run`) and turns the recording of a crewmate's turns on or off (`crew::record`).
//! Owner clients only: a connection that names itself `crewmate:<id>` is refused for all three, because an agent that
//! could ask what its policy allows without trying it would learn where the edges are for free.

use serde_json::{Value, json};

use crate::crew::dry_run::{self, PolicyEdit, Request, SimEvent};
use crate::crew::record;
use crate::server::Hub;
use atlas_core::progress::Failure;

pub(crate) struct Args {
    pub crewmate: String,
    pub replay: Option<String>,
    pub replay_ref: Option<String>,
    pub policy: Vec<Value>,
    pub triggers: Option<Vec<Value>>,
    pub events: Vec<Value>,
    pub origin: Option<String>,
    pub prompt: Option<String>,
    pub read_only: bool,
}

fn refuse_crewmate(origin: &str) -> Result<(), Failure> {
    if origin.starts_with("crewmate:") {
        return Err("only the owner can rehearse a change or set recording".into());
    }
    Ok(())
}

fn list_of<T: serde::de::DeserializeOwned>(
    field: &str,
    items: Vec<Value>,
) -> Result<Vec<T>, Failure> {
    items
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            serde_json::from_value(v)
                .map_err(|e| dry_run::invalid(field, format!("{field} {}: {e}", i + 1)).into())
        })
        .collect()
}

/// `CrewDryRun`
pub(crate) async fn run(hub: &Hub, a: Args, origin: &str) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    let (replay, reference) = match (a.replay, a.replay_ref) {
        (Some(text), r) => (text, r.unwrap_or_else(|| "inline".into())),
        (None, Some(r)) => (
            record::read(&hub.crew.store, &a.crewmate, &r).ok_or_else(|| {
                dry_run::invalid("replay", format!("no recording {r:?} of this crewmate"))
            })?,
            r,
        ),
        (None, None) => {
            return Err(
                dry_run::invalid("replay", "send replay (the file's text) or replay_ref").into(),
            );
        }
    };
    let req = Request {
        crewmate: a.crewmate.clone(),
        replay,
        replay_ref: reference.clone(),
        policy: list_of::<PolicyEdit>("policy", a.policy)?,
        triggers: a.triggers,
        events: list_of::<SimEvent>("events", a.events)?,
        origin: a.origin,
        prompt: a.prompt,
        read_only: a.read_only,
        keep: false,
    };
    let report = dry_run::run(&hub.dir, &req).await?;
    // The live crew's one line: someone read the policy against recorded calls. The scratch hub's own audit is deleted.
    hub.crew.audit.record(
        Some(&a.crewmate),
        "dry_run",
        json!({"id": report.id, "replay": reference, "overlay": report.overlay,
               "steps": report.steps.len(), "changed": report.summary.changed, "device": origin}),
    );
    Ok(serde_json::to_value(&report).map_err(|e| e.to_string())?)
}

/// `CrewReplays`
pub(crate) fn replays(hub: &Hub, crewmate: &str, origin: &str) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    if hub.crew.store.load_crewmate(crewmate).is_err() {
        return Err(dry_run::invalid("crewmate", format!("crewmate {crewmate} not found")).into());
    }
    let s = record::settings(&hub.crew.store, crewmate);
    let list: Vec<Value> = record::list(&hub.crew.store, crewmate)
        .into_iter()
        .map(|(file, bytes, modified)| {
            let reference = file
                .strip_suffix(".replay.jsonl")
                .map(|n| match n.rsplit_once('-') {
                    Some((task, turn)) => format!("task:{task}:{turn}"),
                    None => format!("task:{n}"),
                })
                .unwrap_or_default();
            json!({"ref": reference, "file": file, "bytes": bytes, "modified": modified})
        })
        .collect();
    Ok(json!({"recording": {"enabled": s.enabled, "keep": s.keep}, "replays": list}))
}

/// `CrewmateRecordingSet`
pub(crate) fn set_recording(
    hub: &Hub,
    id: &str,
    enabled: bool,
    keep: Option<usize>,
    origin: &str,
) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    if let Some(k) = keep
        && !(1..=record::MAX_KEEP).contains(&k)
    {
        return Err(crate::protocol::invalid_argument(
            "keep",
            "invalid",
            format!("keep is 1 to {}", record::MAX_KEEP),
        )
        .into());
    }
    let old = record::settings(&hub.crew.store, id);
    let new = record::Settings {
        enabled,
        keep: keep.unwrap_or(old.keep),
    };
    record::set_settings(&hub.crew.store, id, &new)
        .map_err(|e| dry_run::invalid("crewmate", format!("crewmate {id}: {e}")))?;
    hub.crew.audit.record(
        Some(id),
        "config_changed",
        json!({"field": "recording", "enabled": new.enabled, "keep": new.keep, "was": old.enabled, "device": origin}),
    );
    Ok(json!({"recording": {"enabled": new.enabled, "keep": new.keep}}))
}
