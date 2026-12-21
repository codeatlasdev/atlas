//! The limits of an automation (#690): `cooldown_s`, `max_per_hour`, `max_queued`, `missed`, `quiet_ok`, `read_only`, and what its
//! tasks may ask a person (#1065): `actions`, `card_timeout_minutes`.
//!
//! On the wire they are fields of the [`Trigger`](super::Trigger), next to its prompt. On disk they are not in
//! `crewmate.json`: a rolled-back hostd rewrites that file through its own structs and drops the fields it does not
//! know, which would take every limit off a crewmate that was bounded. They live in `crew/<id>/trigger-gates.json`,
//! `{"<trigger id>": {...}}`, which an older hostd never touches; [`CrewStore::save_crewmate`](super::CrewStore)
//! splits them out and [`CrewStore::load_crewmate`](super::CrewStore) puts them back by trigger id. Every reader of
//! a crewmate sees whole triggers; no file stores a limit twice.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::Crewmate;
use crate::paths;

const FILE: &str = "trigger-gates.json";

/// What a schedule or an interval does about occurrences that came due while hostd was off, or the crewmate held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Missed {
    /// Nothing runs for what was missed; the next occurrence on time does.
    Skip,
    /// One run, however many occurrences were missed: what every schedule did before this field.
    RunOnce,
    /// One run for each occurrence that was missed (at most [`MAX_DUE`](crate::crew::schedule::MAX_DUE)).
    CatchUp,
}

/// The optional limits of one trigger. Every field is absent until the owner sets it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    /// The shortest time between two runs this trigger starts, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown_s: Option<u64>,
    /// The most runs it starts in any hour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_per_hour: Option<u32>,
    /// The most tasks of this automation that wait in the queue at once (#1057); a start past it is skipped. Absent:
    /// one for a schedule, an interval and an after-crewmate chain (a round that finds the last one still waiting adds
    /// nothing), none for the kinds whose every event is its own (a webhook, a GitHub event, a file, a service), and
    /// none for a schedule or interval that asked for `missed: catch_up` (it wants every occurrence run).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_queued: Option<u32>,
    /// `schedule` and `interval` only. Absent: [`Missed::RunOnce`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missed: Option<Missed>,
    /// The agent may end a run with `ATLAS_ACTION {"kind":"quiet"}` and notify nobody.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet_ok: bool,
    /// Every task this automation starts is read-only (`Task::read_only`, #1243): it is copied onto the task when the task
    /// is made, so editing the automation never changes a task already queued.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// `false`: nobody answers the tasks of this automation (#1065). hostd leaves the `ATLAS_ACTION` instruction out of
    /// their prompt, says so to the agent, refuses its `ask_user` and drops any card it raises anyway. Absent (or `true`):
    /// the agent may ask, as it always could.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<bool>,
    /// How long a card of a task of this automation waits for an answer before it expires and the task ends, in minutes
    /// (#1065). Absent: [`DEFAULT_CARD_TIMEOUT_MINUTES`]; `0`: no expiry of its own (a card waits as long as any card does).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_timeout_minutes: Option<u32>,
}

/// How long a card of an unattended task waits when its automation names no time, in minutes.
pub const DEFAULT_CARD_TIMEOUT_MINUTES: u32 = 30;
/// The longest `card_timeout_minutes` an automation may name (a week).
pub const MAX_CARD_TIMEOUT_MINUTES: u32 = 7 * 24 * 60;

impl Gate {
    /// No limit set: nothing to keep.
    pub fn is_empty(&self) -> bool {
        *self == Gate::default()
    }

    /// How many tasks of `trigger` may wait in the queue at once: its `max_queued`, else the default of its kind.
    /// `None`: no limit (the crewmate's queue cap still holds).
    pub fn queued_limit(&self, kind: &super::TriggerKind) -> Option<usize> {
        use super::TriggerKind::{Crewmate, Interval, Schedule};
        self.max_queued.map(|n| n as usize).or(match kind {
            Schedule { .. } | Interval { .. } if self.missed_policy() == Missed::CatchUp => None,
            Schedule { .. } | Interval { .. } | Crewmate { .. } => Some(1),
            _ => None,
        })
    }

    /// May the agent of this automation's tasks ask a person (`actions`)?
    pub fn actions_allowed(&self) -> bool {
        self.actions != Some(false)
    }

    /// What the missed-run policy is, with its default.
    pub fn missed_policy(&self) -> Missed {
        self.missed.unwrap_or(Missed::RunOnce)
    }
}

/// `crewmate` as `crewmate.json` keeps it (no limits on its triggers) and the limits by trigger id. Borrowed as it
/// is while no trigger has a limit, which is nearly always.
pub(super) fn split(
    crewmate: &Crewmate,
) -> (std::borrow::Cow<'_, Crewmate>, BTreeMap<String, Gate>) {
    let gates: BTreeMap<String, Gate> = crewmate
        .triggers
        .iter()
        .filter(|t| !t.gate.is_empty())
        .map(|t| (t.id.clone(), t.gate.clone()))
        .collect();
    if gates.is_empty() {
        return (std::borrow::Cow::Borrowed(crewmate), gates);
    }
    let mut bare = crewmate.clone();
    for t in &mut bare.triggers {
        t.gate = Gate::default();
    }
    (std::borrow::Cow::Owned(bare), gates)
}

/// Write the limits next to `crewmate.json` (0600), or remove the file when there are none.
pub(super) fn write(dir: &Path, gates: &BTreeMap<String, Gate>) -> io::Result<()> {
    let path = dir.join(FILE);
    if gates.is_empty() {
        // tree-access: hostd's own file in the crew store, never a crewmate's tree
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let data = serde_json::to_vec_pretty(gates)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    paths::write_private(&path, &data)
}

/// Put the limits of `dir` back on the triggers of `crewmate`. A file that cannot be read leaves them as they are
/// (never a reason to stop a crewmate) and is said in the log.
pub(super) fn merge(dir: &Path, crewmate: &mut Crewmate) {
    let path = dir.join(FILE);
    // tree-access: hostd's own file in the crew store, never a crewmate's tree
    let gates: BTreeMap<String, Gate> = match std::fs::read(&path) {
        Ok(data) => match serde_json::from_slice(&data) {
            Ok(g) => g,
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: {} is unreadable ({e}); crewmate {} has no trigger limits",
                    path.display(),
                    crewmate.id
                );
                return;
            }
        },
        Err(_) => return,
    };
    for t in &mut crewmate.triggers {
        if let Some(g) = gates.get(&t.id) {
            t.gate = g.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::store::CrewStore;

    fn crewmate_with(gate: Gate) -> Crewmate {
        serde_json::from_value(serde_json::json!({
            "id": "c1", "name": "n", "role": "", "agent": "claude", "approval": "ask",
            "created_at": 1,
            "triggers": [
                {"id": "t1", "kind": {"type": "interval", "every_secs": 60}, "enabled": true, "prompt": "p",
                 "cooldown_s": gate.cooldown_s, "max_per_hour": gate.max_per_hour,
                 "max_queued": gate.max_queued, "missed": gate.missed, "quiet_ok": gate.quiet_ok,
                 "read_only": gate.read_only, "actions": gate.actions, "card_timeout_minutes": gate.card_timeout_minutes},
                {"id": "t2", "kind": {"type": "interval", "every_secs": 60}, "enabled": true, "prompt": "p"}
            ]
        }))
        .unwrap()
    }

    // The point of the file: a rolled-back hostd rewrites `crewmate.json` and drops what it does not know, and the
    // limits, kept elsewhere, come back with the next load.
    #[test]
    fn limits_live_beside_crewmate_json_and_survive_a_rewrite_without_them() {
        let t = tempfile::tempdir().unwrap();
        let store = CrewStore::new(t.path());
        let gate = Gate {
            cooldown_s: Some(600),
            max_per_hour: Some(2),
            max_queued: Some(3),
            missed: Some(Missed::Skip),
            quiet_ok: true,
            read_only: true,
            actions: Some(false),
            card_timeout_minutes: Some(10),
        };
        store.save_crewmate(&crewmate_with(gate.clone())).unwrap();

        let dir = store.crewmate_dir("c1");
        let on_disk = std::fs::read_to_string(dir.join("crewmate.json")).unwrap();
        for key in [
            "cooldown_s",
            "max_per_hour",
            "max_queued",
            "missed",
            "quiet_ok",
            "read_only",
            "actions",
            "card_timeout_minutes",
        ] {
            assert!(!on_disk.contains(key), "{key} is in crewmate.json");
        }
        let loaded = store.load_crewmate("c1").unwrap();
        assert_eq!(loaded.triggers[0].gate, gate);
        assert!(loaded.triggers[1].gate.is_empty());

        // The older hostd's rewrite: the same crewmate, no limits.
        let mut older = loaded.clone();
        older.triggers[0].gate = Gate::default();
        std::fs::write(
            dir.join("crewmate.json"),
            serde_json::to_vec(&older).unwrap(),
        )
        .unwrap();
        assert_eq!(store.load_crewmate("c1").unwrap().triggers[0].gate, gate);

        // Taking the limits off removes the file.
        let mut c = store.load_crewmate("c1").unwrap();
        c.triggers[0].gate = Gate::default();
        store.save_crewmate(&c).unwrap();
        assert!(!dir.join("trigger-gates.json").exists());
        assert!(
            store.load_crewmate("c1").unwrap().triggers[0]
                .gate
                .is_empty()
        );
    }

    // A trigger that is deleted takes its limits with it: an id never comes back as another trigger's.
    #[test]
    fn a_removed_trigger_leaves_no_limits_behind() {
        let t = tempfile::tempdir().unwrap();
        let store = CrewStore::new(t.path());
        let mut c = crewmate_with(Gate {
            max_per_hour: Some(1),
            ..Gate::default()
        });
        store.save_crewmate(&c).unwrap();
        c.triggers.retain(|t| t.id != "t1");
        store.save_crewmate(&c).unwrap();
        assert!(!store.crewmate_dir("c1").join("trigger-gates.json").exists());
    }

    #[test]
    fn the_wire_names_are_the_ones_clients_send() {
        let v = serde_json::to_value(Gate {
            cooldown_s: Some(60),
            max_per_hour: Some(3),
            max_queued: Some(2),
            missed: Some(Missed::CatchUp),
            quiet_ok: true,
            read_only: true,
            actions: Some(false),
            card_timeout_minutes: Some(0),
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({"cooldown_s": 60, "max_per_hour": 3, "max_queued": 2, "missed": "catch_up", "quiet_ok": true,
                "read_only": true, "actions": false, "card_timeout_minutes": 0})
        );
        assert_eq!(
            serde_json::to_value(Gate::default()).unwrap(),
            serde_json::json!({})
        );
    }
}
