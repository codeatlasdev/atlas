//! The laws of the state files, checked on histories generated from a seed: two writers, a crash between write and
//! rename, a restart, a truncated file, a file from the future, a repeated row, a newer writer's unknown field.
//!
//! After every step: no identifier twice, no confirmed change lost, unknown fields kept, and the file loads (or was set
//! aside with its bytes). A failure prints the seed and the shortest history that still breaks a law.
//! `ATLAS_LAW_SEED=<n>` replays one seed; `ATLAS_LAW_SEEDS=<count>` runs more.
//!
//! A small generator, not `proptest-state-machine`: the tree has no property crate, the histories are a list of small
//! events, and "drop events while it still fails" is all the shrinking they need.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::*;

/// SplitMix64: the whole history comes from the seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % below as u64) as usize
    }
}

/// `who` is the writer (0 or 1), `pick` chooses an item of what that writer (or the file) holds, `n` names new things.
#[derive(Debug, Clone, Copy)]
enum Event {
    Add {
        who: usize,
        n: usize,
    },
    Remove {
        who: usize,
        pick: usize,
    },
    Rename {
        who: usize,
        pick: usize,
        n: usize,
    },
    Restart {
        who: usize,
    },
    /// The writer dies with its temp file written and not renamed, then starts again.
    Crash {
        who: usize,
        n: usize,
    },
    Truncate {
        pick: usize,
    },
    RepeatRow {
        pick: usize,
    },
    /// A newer Atlas of the same format adds a field this one does not know.
    Unknown {
        pick: usize,
        n: usize,
    },
    Future,
}

fn history(seed: u64) -> Vec<Event> {
    let mut r = Rng(seed);
    let len = 4 + r.next(14);
    (0..len)
        .map(|n| {
            let (who, pick) = (r.next(2), r.next(8));
            match r.next(20) {
                0..=6 => Event::Add { who, n },
                7..=8 => Event::Remove { who, pick },
                9..=10 => Event::Rename { who, pick, n },
                11..=12 => Event::Restart { who },
                13 => Event::Crash { who, n },
                14 => Event::Truncate { pick },
                15..=16 => Event::RepeatRow { pick },
                17..=18 => Event::Unknown { pick, n },
                _ => Event::Future,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Projects,
    Workspace,
}

impl Kind {
    fn spec(self) -> &'static Spec {
        match self {
            Kind::Projects => &projects::SPEC,
            Kind::Workspace => &workspace::SPEC,
        }
    }

    fn rows(self, doc: &mut Value) -> &mut Vec<Value> {
        let list = match self {
            Kind::Projects => doc,
            Kind::Workspace => &mut doc["tabs"],
        };
        list.as_array_mut().expect("a list of rows")
    }

    /// The field a rename changes.
    fn name_key(self) -> &'static str {
        match self {
            Kind::Projects => "added",
            Kind::Workspace => "label",
        }
    }

    fn add(self, doc: &mut Value, id: &str) {
        match self {
            Kind::Projects => doc
                .as_array_mut()
                .expect("a list")
                .push(json!({"id": id, "root": format!("/r/{id}"), "added": id})),
            Kind::Workspace => {
                if doc.get("tabs").is_none() {
                    doc["version"] = json!(1);
                    doc["tabs"] = json!([]);
                    doc["groups"] =
                        json!([{"id": "g", "worktreeId": "w", "activeTab": null, "order": []}]);
                    doc["layouts"] = json!({"w": {"type": "leaf", "group": "g"}});
                }
                doc["tabs"].as_array_mut().expect("tabs").push(
                    json!({"id": id, "worktreeId": "w", "groupId": "g", "kind": "editor", "label": id}),
                );
                let group = &mut doc["groups"][0];
                group["activeTab"] = json!(id);
                group["order"]
                    .as_array_mut()
                    .expect("order")
                    .push(json!(id));
            }
        }
    }

    fn remove(self, doc: &mut Value, id: &str) {
        self.rows(doc).retain(|r| r["id"] != id);
        if let Kind::Workspace = self {
            let group = &mut doc["groups"][0];
            group["order"]
                .as_array_mut()
                .expect("order")
                .retain(|x| x != id);
            group["activeTab"] = group["order"].get(0).cloned().unwrap_or(Value::Null);
        }
    }

    fn ids(self, doc: &mut Value) -> Vec<String> {
        if let Kind::Workspace = self
            && doc.get("tabs").is_none()
        {
            return Vec::new();
        }
        self.rows(doc)
            .iter()
            .map(|r| r["id"].as_str().unwrap_or_default().to_string())
            .collect()
    }
}

/// One Atlas process: what it holds in memory.
#[derive(Default)]
struct Writer {
    held: Held,
    doc: Value,
}

impl Writer {
    fn start(kind: Kind, path: &Path) -> Result<Self, String> {
        let mut w = Writer::default();
        match kind {
            // Every projects.json edit reads the file again: there is nothing to hold.
            Kind::Projects => match load(path, kind.spec()) {
                Ok(l) => w.doc = l.doc,
                Err(Error::Newer(..)) => w.doc = json!([]),
                Err(e) => return Err(format!("does not load: {e}")),
            },
            Kind::Workspace => match w.held.load(path, kind.spec()) {
                Ok(l) => w.doc = l.doc,
                Err(Error::Newer(..)) => w.doc = json!({}),
                Err(e) => return Err(format!("does not load: {e}")),
            },
        }
        Ok(w)
    }

    /// Apply `change` to this writer's document and save it. `Ok` is a confirmed change.
    fn change(
        &mut self,
        kind: Kind,
        path: &Path,
        change: impl Fn(&mut Value),
    ) -> Result<(), Error> {
        match kind {
            Kind::Projects => update(path, kind.spec(), |doc| {
                change(doc);
                Ok::<_, Error>(())
            }),
            Kind::Workspace => {
                change(&mut self.doc);
                self.held.save(path, kind.spec(), self.doc.clone())
            }
        }
    }
}

/// What must be in the file.
#[derive(Default)]
struct Model {
    /// Confirmed rows and their confirmed name.
    rows: BTreeMap<String, String>,
    /// Rows a confirmed change removed.
    gone: BTreeSet<String>,
    /// Unknown fields a newer writer put on a row.
    unknown: BTreeMap<String, String>,
    future: Option<Vec<u8>>,
}

/// Replace the file the way another writer would, with no rules of ours.
fn raw_write(path: &Path, doc: &Value) {
    std::fs::write(path, serde_json::to_vec(doc).expect("json")).expect("write");
}

fn raw(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn file(kind: Kind, dir: &Path) -> PathBuf {
    match kind {
        Kind::Projects => projects::path_in(dir),
        Kind::Workspace => workspace::path_in(dir),
    }
}

fn run(kind: Kind, events: &[Event]) -> Result<(), String> {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = file(kind, dir.path());
    let mut writers = [Writer::start(kind, &path)?, Writer::start(kind, &path)?];
    let mut model = Model::default();
    for (step, event) in events.iter().enumerate() {
        apply(kind, &path, &mut writers, &mut model, *event)
            .and_then(|()| laws(kind, &path, &model))
            .map_err(|e| format!("step {step} {event:?}: {e}"))?;
    }
    Ok(())
}

fn apply(
    kind: Kind,
    path: &Path,
    writers: &mut [Writer; 2],
    model: &mut Model,
    event: Event,
) -> Result<(), String> {
    // A change on a file from the future is refused; anything else that fails is a broken law.
    let refused = |r: Result<(), Error>, model: &Model| match r {
        Ok(()) => Ok(true),
        Err(Error::Newer(..)) if model.future.is_some() => Ok(false),
        Err(e) => Err(format!("a save failed: {e}")),
    };
    match event {
        Event::Add { who, n } => {
            let id = format!("w{who}-{n}");
            let r = writers[who].change(kind, path, |d| kind.add(d, &id));
            if refused(r, model)? {
                model.rows.insert(id.clone(), id);
            }
        }
        Event::Remove { who, pick } => {
            let ids = own_ids(kind, path, &mut writers[who]);
            if let Some(id) = ids.get(pick % ids.len().max(1)).cloned() {
                let r = writers[who].change(kind, path, |d| kind.remove(d, &id));
                if refused(r, model)? {
                    model.rows.remove(&id);
                    model.unknown.remove(&id);
                    model.gone.insert(id);
                }
            }
        }
        Event::Rename { who, pick, n } => {
            let ids = own_ids(kind, path, &mut writers[who]);
            if let Some(id) = ids.get(pick % ids.len().max(1)).cloned() {
                let name = format!("name-{n}");
                let r = writers[who].change(kind, path, |d| {
                    for row in kind.rows(d) {
                        if row["id"] == id.as_str() {
                            row[kind.name_key()] = json!(name);
                        }
                    }
                });
                if refused(r, model)? && model.rows.contains_key(&id) {
                    model.rows.insert(id, name);
                }
            }
        }
        Event::Restart { who } => writers[who] = Writer::start(kind, path)?,
        Event::Crash { who, n } => {
            let mut doc = writers[who].doc.clone();
            kind.add(&mut doc, &format!("unconfirmed-{n}"));
            let text = serde_json::to_vec(&doc).expect("json");
            let name = path.file_name().expect("name").to_string_lossy();
            std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
            std::fs::write(
                path.with_file_name(format!("{name}.tmp-999999999-{n}")),
                &text[..text.len() / 2],
            )
            .expect("temp");
            writers[who] = Writer::start(kind, path)?;
        }
        Event::Truncate { pick } => {
            let Ok(bytes) = std::fs::read(path) else {
                return Ok(());
            };
            // Short of the closing bracket: what is left is never a whole document.
            let cut = pick * bytes.len().saturating_sub(1) / 8;
            std::fs::write(path, &bytes[..cut]).expect("truncate");
            *model = Model::default();
            load(path, kind.spec()).map_err(|e| format!("a truncated file does not load: {e}"))?;
            let kept = check(path, kind.spec(), false)
                .copies
                .iter()
                .any(|c| std::fs::read(c).is_ok_and(|b| b == bytes[..cut]));
            if !kept {
                return Err("the truncated file's bytes were not kept".into());
            }
        }
        Event::RepeatRow { pick } => {
            if model.future.is_none()
                && let Some(mut doc) = raw(path)
                && !kind.ids(&mut doc).is_empty()
            {
                let rows = kind.rows(&mut doc);
                let row = rows[pick % rows.len()].clone();
                rows.push(row);
                raw_write(path, &doc);
            }
        }
        Event::Unknown { pick, n } => {
            if model.future.is_none()
                && let Some(mut doc) = raw(path)
                && !kind.ids(&mut doc).is_empty()
            {
                let rows = kind.rows(&mut doc);
                let at = pick % rows.len();
                let id = rows[at]["id"].as_str().unwrap_or_default().to_string();
                let value = format!("unknown-{n}");
                for row in rows {
                    if row["id"] == id.as_str() {
                        row["fromANewerAtlas"] = json!(value);
                    }
                }
                raw_write(path, &doc);
                if model.rows.contains_key(&id) {
                    model.unknown.insert(id, value);
                }
            }
        }
        Event::Future => {
            let doc = match kind {
                Kind::Projects => json!({"version": 2, "projects": []}),
                Kind::Workspace => json!({"version": 2, "spaces": {}}),
            };
            std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
            raw_write(path, &doc);
            *model = Model {
                future: std::fs::read(path).ok(),
                ..Model::default()
            };
        }
    }
    Ok(())
}

/// What a writer can act on: the app acts on what it holds, a registry edit on what the file holds.
fn own_ids(kind: Kind, path: &Path, writer: &mut Writer) -> Vec<String> {
    match kind {
        Kind::Projects => match read(path, kind.spec()) {
            Ok(r) => kind.ids(&mut r.doc.clone()),
            Err(_) => Vec::new(),
        },
        Kind::Workspace => kind.ids(&mut writer.doc),
    }
}

fn laws(kind: Kind, path: &Path, model: &Model) -> Result<(), String> {
    if let Some(bytes) = &model.future {
        return match std::fs::read(path) {
            Ok(now) if now == *bytes => Ok(()),
            _ => Err("a newer Atlas's file was changed".into()),
        };
    }
    let mut doc = load(path, kind.spec())
        .map_err(|e| format!("does not load: {e}"))?
        .doc;
    let ids = kind.ids(&mut doc);
    let mut seen = BTreeSet::new();
    if let Some(twice) = ids.iter().find(|id| !seen.insert(id.as_str())) {
        return Err(format!("identifier {twice} twice"));
    }
    if let Some(back) = model.gone.iter().find(|id| seen.contains(id.as_str())) {
        return Err(format!("removed row {back} came back"));
    }
    if model.rows.is_empty() {
        return Ok(());
    }
    for row in kind.rows(&mut doc) {
        let id = row["id"].as_str().unwrap_or_default();
        if let Some(name) = model.rows.get(id)
            && row[kind.name_key()] != name.as_str()
        {
            return Err(format!(
                "confirmed name of {id} lost: wanted {name}, found {}",
                row[kind.name_key()]
            ));
        }
        if let Some(value) = model.unknown.get(id)
            && row["fromANewerAtlas"] != value.as_str()
        {
            return Err(format!("unknown field of {id} lost"));
        }
    }
    match model.rows.keys().find(|id| !seen.contains(id.as_str())) {
        Some(lost) => Err(format!("confirmed row {lost} lost")),
        None => Ok(()),
    }
}

/// Drop events while the history still breaks a law.
fn shortest(kind: Kind, mut events: Vec<Event>) -> Vec<Event> {
    let mut at = 0;
    while at < events.len() {
        let mut without = events.clone();
        without.remove(at);
        if run(kind, &without).is_err() {
            events = without;
            at = 0;
        } else {
            at += 1;
        }
    }
    events
}

fn check_laws(kind: Kind) {
    let var = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let seeds = match var("ATLAS_LAW_SEED") {
        Some(one) => one..one + 1,
        None => 0..var("ATLAS_LAW_SEEDS").unwrap_or(64),
    };
    for seed in seeds {
        if run(kind, &history(seed)).is_err() {
            let small = shortest(kind, history(seed));
            let why = run(kind, &small).expect_err("still fails");
            panic!("{kind:?}: seed {seed}: {why}\nshortest history: {small:#?}");
        }
    }
}

#[test]
fn projects_json_keeps_its_laws_on_generated_histories() {
    check_laws(Kind::Projects);
}

#[test]
fn workspace_json_keeps_its_laws_on_generated_histories() {
    check_laws(Kind::Workspace);
}

/// An older Atlas beside this one (or a page bug) breaks the file again before every save, which is every 300 ms: the
/// copies, the log lines and the log itself stay bounded, and the person's only copy of an unreadable file is kept.
#[test]
fn a_file_broken_again_before_every_save_does_not_grow_the_folder_without_bound() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = workspace::path_in(dir.path());
    std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
    let corrupt: Vec<PathBuf> = (1..=5)
        .map(|n| path.with_file_name(format!("workspace.json.corrupt-{n}")))
        .collect();
    for c in &corrupt {
        std::fs::write(c, "only copy").expect("write");
    }
    let tab = json!({"id": "a", "worktreeId": "w", "groupId": "g"});
    // Needs a repair both on disk and as the page sends it.
    let broken = |n: usize| {
        json!({"n": n, "tabs": [tab, tab], "groups": [{"id": "g", "worktreeId": "w", "activeTab": "a", "order": ["a"]}],
            "layouts": {"w": {"type": "leaf", "group": "g"}}})
    };
    let mut held = Held::default();
    held.load(&path, &workspace::SPEC).expect("load");
    for n in 0..20 {
        raw_write(&path, &broken(1000 + n));
        held.save(&path, &workspace::SPEC, broken(n)).expect("save");
    }
    let named = |tag: &str| {
        std::fs::read_dir(path.parent().expect("dir"))
            .expect("read_dir")
            .filter(|e| {
                e.as_ref()
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .contains(tag)
            })
            .count()
    };
    let log = std::fs::read_to_string(path.with_file_name("state.log")).expect("log");
    assert_eq!(
        named(".repaired-"),
        1,
        "the same repair is copied once: {log}"
    );
    assert_eq!(
        log.lines().count(),
        2,
        "and logged once for the edit, once for the file: {log}"
    );
    // Other writers, other launches: only the newest few copies stay.
    for n in 0..20 {
        raw_write(&path, &broken(n));
        load(&path, &workspace::SPEC).expect("load");
    }
    assert_eq!(named(".repaired-"), KEPT_REPAIRS);
    assert!(
        corrupt.iter().all(|c| c.exists()),
        "an unreadable file's copy is never removed"
    );
}

#[test]
fn the_state_log_has_a_size_cap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("projects.json");
    let log_path = dir.path().join("state.log");
    std::fs::write(&log_path, vec![b'x'; LOG_CAP as usize + 1]).expect("write");
    raw_write(
        &path,
        &json!([{"id": "a", "root": "/a", "added": ""}, {"id": "a", "root": "/a", "added": ""}]),
    );
    load(&path, &projects::SPEC).expect("load");
    assert!(std::fs::metadata(&log_path).expect("log").len() < 1024);
}
