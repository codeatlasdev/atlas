//! Where `session: per_subject` is kept on disk (#1323).
//!
//! On the wire the setting is `per_subject`, on the crewmate and on its automations. On disk it is not in
//! `crewmate.json`: a hostd from before it cannot parse that word, would skip the whole crewmate (an outage, not a
//! degraded setting), and a rolled-back one rewrites that file through its own structs anyway. `crewmate.json` says
//! `fresh` in its place, which every hostd reads and which is the safe reading (each task of an older hostd starts a
//! conversation of its own: nothing is mixed, only the context is lost), and `session-per-subject.json` says where the
//! word applies: `{"crewmate": true, "triggers": ["<trigger id>", ...]}`. An older hostd never touches that file, so
//! updating again restores the setting. [`CrewStore::save_crewmate`](super::CrewStore) splits it out and
//! [`CrewStore::load_crewmate`](super::CrewStore) puts it back. A place an older hostd changed to something else
//! meanwhile (`continue`) keeps what it was changed to.

use std::borrow::Cow;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{Crewmate, SessionMode};
use crate::paths;

const FILE: &str = "session-per-subject.json";

#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Places {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    crewmate: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    triggers: Vec<String>,
}

impl Places {
    fn is_empty(&self) -> bool {
        !self.crewmate && self.triggers.is_empty()
    }
}

/// `crewmate` as `crewmate.json` keeps it (`fresh` where it is `per_subject`) and where the word applies. Borrowed as it is
/// while nothing is `per_subject`, which is nearly always.
pub(super) fn split(crewmate: Cow<'_, Crewmate>) -> (Cow<'_, Crewmate>, Places) {
    let places = Places {
        crewmate: crewmate.session == SessionMode::PerSubject,
        triggers: crewmate
            .triggers
            .iter()
            .filter(|t| t.session == Some(SessionMode::PerSubject))
            .map(|t| t.id.clone())
            .collect(),
    };
    if places.is_empty() {
        return (crewmate, places);
    }
    let mut bare = crewmate.into_owned();
    if places.crewmate {
        bare.session = SessionMode::Fresh;
    }
    for t in &mut bare.triggers {
        if t.session == Some(SessionMode::PerSubject) {
            t.session = Some(SessionMode::Fresh);
        }
    }
    (Cow::Owned(bare), places)
}

/// Write where the word applies next to `crewmate.json` (0600), or remove the file when it applies nowhere.
pub(super) fn write(dir: &Path, places: &Places) -> io::Result<()> {
    let path = dir.join(FILE);
    if places.is_empty() {
        // tree-access: hostd's own file in the crew store, never a crewmate's tree
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let data = serde_json::to_vec_pretty(places)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    paths::write_private(&path, &data)
}

/// Put `per_subject` back where `dir` says it was, on what `crewmate.json` still calls `fresh`. A file that cannot be read
/// leaves the crewmate as it is (`fresh`: never a reason to stop one) and is said in the log.
pub(super) fn merge(dir: &Path, crewmate: &mut Crewmate) {
    let path = dir.join(FILE);
    // tree-access: hostd's own file in the crew store, never a crewmate's tree
    let places: Places = match std::fs::read(&path) {
        Ok(data) => match serde_json::from_slice(&data) {
            Ok(p) => p,
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: {} is unreadable ({e}); crewmate {} keeps `fresh` where it said `per_subject`",
                    path.display(),
                    crewmate.id
                );
                return;
            }
        },
        Err(_) => return,
    };
    if places.crewmate && crewmate.session == SessionMode::Fresh {
        crewmate.session = SessionMode::PerSubject;
    }
    for t in &mut crewmate.triggers {
        if t.session == Some(SessionMode::Fresh) && places.triggers.contains(&t.id) {
            t.session = Some(SessionMode::PerSubject);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::store::CrewStore;

    fn crewmate(session: &str, t1: Option<&str>) -> Crewmate {
        let mut trigger = serde_json::json!({"id": "t1", "kind": {"type": "interval", "every_secs": 60},
                                              "enabled": true, "prompt": "p"});
        if let Some(s) = t1 {
            trigger["session"] = s.into();
        }
        serde_json::from_value(serde_json::json!({
            "id": "c1", "name": "n", "role": "", "agent": "claude", "approval": "ask", "created_at": 1,
            "session": session,
            "triggers": [trigger, {"id": "t2", "kind": {"type": "interval", "every_secs": 60}, "enabled": true, "prompt": "p"}]
        }))
        .unwrap()
    }

    // The point of the file: `crewmate.json` is readable by a hostd that does not know the word (it says `fresh`, so that hostd
    // starts every task new instead of skipping the crewmate), a rewrite by it changes nothing here, and the setting is back
    // when this hostd reads again.
    #[test]
    fn per_subject_is_fresh_in_crewmate_json_and_comes_back_after_an_older_hostd_rewrote_it() {
        let t = tempfile::tempdir().unwrap();
        let store = CrewStore::new(t.path());
        store
            .save_crewmate(&crewmate("per_subject", Some("per_subject")))
            .unwrap();
        let dir = store.crewmate_dir("c1");
        let on_disk = std::fs::read_to_string(dir.join("crewmate.json")).unwrap();
        assert!(!on_disk.contains("per_subject"), "{on_disk}");
        let v: serde_json::Value = serde_json::from_str(&on_disk).unwrap();
        // `session` is `fresh` (absent for the crewmate: it is the default) and the automation's says `fresh`.
        assert!(v.get("session").is_none_or(|s| s == "fresh"), "{v}");
        assert_eq!(v["triggers"][0]["session"], "fresh");

        let loaded = store.load_crewmate("c1").unwrap();
        assert_eq!(loaded.session, SessionMode::PerSubject);
        assert_eq!(loaded.triggers[0].session, Some(SessionMode::PerSubject));
        assert_eq!(loaded.triggers[1].session, None);

        // An older hostd rewrites `crewmate.json` through its own structs: it knows `fresh`, and nothing of the file.
        std::fs::write(dir.join("crewmate.json"), on_disk.as_bytes()).unwrap();
        let again = store.load_crewmate("c1").unwrap();
        assert_eq!(again.session, SessionMode::PerSubject);
        assert_eq!(again.triggers[0].session, Some(SessionMode::PerSubject));

        // What the older hostd changed on purpose wins: `continue` stays `continue`.
        let mut changed: serde_json::Value = serde_json::from_str(&on_disk).unwrap();
        changed["session"] = "continue".into();
        changed["triggers"][0]["session"] = "continue".into();
        std::fs::write(dir.join("crewmate.json"), changed.to_string()).unwrap();
        let kept = store.load_crewmate("c1").unwrap();
        assert_eq!(kept.session, SessionMode::Continue);
        assert_eq!(kept.triggers[0].session, Some(SessionMode::Continue));

        // Saying something else takes the file away, and with it the setting.
        let mut c = store.load_crewmate("c1").unwrap();
        c.session = SessionMode::Fresh;
        c.triggers[0].session = None;
        store.save_crewmate(&c).unwrap();
        assert!(!dir.join(FILE).exists());
        assert_eq!(
            store.load_crewmate("c1").unwrap().session,
            SessionMode::Fresh
        );
    }

    // A file nobody can read never stops a crewmate: it is `fresh`, as an older hostd reads it.
    #[test]
    fn an_unreadable_file_leaves_the_crewmate_fresh() {
        let t = tempfile::tempdir().unwrap();
        let store = CrewStore::new(t.path());
        store.save_crewmate(&crewmate("per_subject", None)).unwrap();
        std::fs::write(store.crewmate_dir("c1").join(FILE), "{not json").unwrap();
        assert_eq!(
            store.load_crewmate("c1").unwrap().session,
            SessionMode::Fresh
        );
    }
}
