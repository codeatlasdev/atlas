//! `~/.atlas/desktop/workspace.json`: worktrees, tabs, pane layouts, unread, diff comments, agent feed. The page owns
//! the document; reading, repairing, merging two apps' saves and setting a bad file aside are `atlas_core::state`'s
//! (the rules: `atlas_core::state::workspace`).

use std::path::{Path, PathBuf};

use atlas_core::state::{self, Held, workspace::SPEC};
use serde::Serialize;
use serde_json::Value;

/// What this app holds of the file: its next save is measured against it.
static HELD: parking_lot::Mutex<Option<Held>> = parking_lot::Mutex::new(None);

pub fn path() -> Result<PathBuf, String> {
    dirs::home_dir()
        .map(|h| state::workspace::path_in(&h.join(".atlas")))
        .ok_or_else(|| "cannot locate home directory".to_string())
}

/// What the page gets from `workspace_load`: the saved document (`null`: start empty) and, when the file on disk
/// could not be used, what became of it (`lib/stores/workspacePersist.svelte.ts` reads these keys).
#[derive(Debug, Serialize, PartialEq)]
pub struct WorkspaceLoad {
    pub doc: Value,
    pub recovered: Option<Recovered>,
}

/// A workspace file that could not be used. `kept` is where its bytes now are; `None` means it is still at `path` (an
/// I/O error, a locked file, a `newer` Atlas's file): the page then starts empty and must not save over it.
#[derive(Debug, Serialize, PartialEq)]
pub struct Recovered {
    pub path: String,
    pub kept: Option<String>,
    pub error: Option<String>,
    pub newer: bool,
}

impl Recovered {
    fn kept(path: &Path, aside: &Path) -> Self {
        Self {
            path: path.display().to_string(),
            kept: Some(aside.display().to_string()),
            error: None,
            newer: false,
        }
    }

    fn stuck(path: &Path, error: impl std::fmt::Display) -> Self {
        Self {
            path: path.display().to_string(),
            kept: None,
            error: Some(error.to_string()),
            newer: false,
        }
    }
}

/// Missing file or JSON `null`: no document, nothing to report. A workspace: the repaired document. Anything else is
/// set aside and reported, never an error.
fn load_at(held: &mut Held, p: &Path) -> WorkspaceLoad {
    match held.load(p, &SPEC) {
        Ok(l) => WorkspaceLoad {
            doc: l.doc,
            recovered: l.set_aside.map(|aside| Recovered::kept(p, &aside)),
        },
        Err(e) => WorkspaceLoad {
            doc: Value::Null,
            recovered: Some(Recovered {
                newer: matches!(e, state::Error::Newer(..)),
                ..Recovered::stuck(p, e)
            }),
        },
    }
}

#[cfg(test)]
fn none() -> WorkspaceLoad {
    WorkspaceLoad {
        doc: Value::Null,
        recovered: None,
    }
}

/// Off the main thread: the file's lock can be held by another process for up to 10 s, and the window must not freeze.
#[tauri::command(async)]
pub fn workspace_load() -> WorkspaceLoad {
    match path() {
        Ok(p) => load_at(HELD.lock().get_or_insert_default(), &p),
        Err(e) => WorkspaceLoad {
            doc: Value::Null,
            recovered: Some(Recovered::stuck(Path::new("workspace.json"), e)),
        },
    }
}

/// Off the main thread like [`workspace_load`]. The page sends one save at a time, which keeps them in order.
#[tauri::command(async)]
pub fn workspace_save(doc: Value) -> Result<(), String> {
    HELD.lock()
        .get_or_insert_default()
        .save(&path()?, &SPEC, doc)
        .map_err(|e| e.to_string())
}

/// Wait for a save in flight, so quitting does not cut it off.
pub fn finish_save() {
    drop(HELD.lock());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file(content: Option<&[u8]>) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("desktop/workspace.json");
        if let Some(c) = content {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, c).unwrap();
        }
        (dir, p)
    }

    fn names(p: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(p.parent().unwrap())
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    // Incident: `workspace_load` returned an error for a file that was not valid JSON, so the page
    // never set `ws.loaded`, the ready gate never opened and the app sat on its loading state for good. A crash
    // mid-write on an old build, a full disk or a hand edit was enough.
    #[test]
    fn a_file_that_is_not_a_workspace_is_set_aside_and_the_app_starts_empty() {
        for (what, bytes) in [
            (
                "truncated JSON",
                &br#"{"version":1,"worktrees":[{"id":"#[..],
            ),
            ("an empty file", &b""[..]),
            ("only whitespace", &b" \n"[..]),
            ("an array", &b"[1,2]"[..]),
            ("a number", &b"42"[..]),
            ("text", &b"not json at all"[..]),
        ] {
            let (_dir, p) = file(Some(bytes));
            let got = load_at(&mut Held::default(), &p);
            assert_eq!(got.doc, Value::Null, "{what}");
            let r = got
                .recovered
                .unwrap_or_else(|| panic!("{what}: nothing reported"));
            assert_eq!(r.error, None, "{what}");
            let kept = PathBuf::from(r.kept.unwrap_or_else(|| panic!("{what}: not kept")));
            assert!(
                kept.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("workspace.json.corrupt-"),
                "{what}: {kept:?}"
            );
            assert_eq!(
                std::fs::read(&kept).unwrap(),
                bytes,
                "{what}: the user's bytes are kept"
            );
            assert!(!p.exists(), "{what}: the path is free for the next save");
        }
    }

    #[test]
    fn a_missing_file_and_a_null_are_a_first_run_not_an_incident() {
        let (_dir, p) = file(None);
        assert_eq!(load_at(&mut Held::default(), &p), none());
        assert!(
            !p.exists() && !p.parent().unwrap().exists(),
            "reading creates nothing"
        );
        let (_dir, p) = file(Some(b"null"));
        assert_eq!(load_at(&mut Held::default(), &p), none());
        assert_eq!(names(&p), ["workspace.json"], "a null is left alone");
    }

    #[test]
    fn a_valid_document_is_returned_untouched() {
        let doc = json!({"version": 1, "worktrees": [], "selected": null});
        let (_dir, p) = file(Some(doc.to_string().as_bytes()));
        let got = load_at(&mut Held::default(), &p);
        assert_eq!(
            got,
            WorkspaceLoad {
                doc,
                recovered: None
            }
        );
        assert_eq!(names(&p), ["workspace.json"]);
    }

    // A file that cannot be read (not "does not parse") is not the user's data being wrong: it stays where it is and
    // the page is told not to save over it.
    #[test]
    fn a_file_that_cannot_be_read_stays_put_and_is_reported_as_not_kept() {
        let (_dir, p) = file(None);
        std::fs::create_dir_all(&p).unwrap(); // a directory where the file should be
        let got = load_at(&mut Held::default(), &p);
        assert_eq!(got.doc, Value::Null);
        let r = got.recovered.unwrap();
        assert_eq!(r.kept, None);
        assert!(r.error.is_some());
        assert!(p.is_dir());
    }

    // The page and `Recovered` agree on these keys (the same literal is the mock of workspacePersist.test.ts).
    #[test]
    fn the_page_reads_doc_recovered_path_kept_and_error() {
        let (_dir, p) = file(Some(b"{"));
        let v = serde_json::to_value(load_at(&mut Held::default(), &p)).unwrap();
        let r = &v["recovered"];
        assert!(v["doc"].is_null());
        assert_eq!(r["path"], p.display().to_string());
        assert!(
            r["kept"]
                .as_str()
                .unwrap()
                .contains("workspace.json.corrupt-")
        );
        assert!(r["error"].is_null());
        let v = serde_json::to_value(none()).unwrap();
        assert_eq!(v, json!({"doc": null, "recovered": null}));
        let v = serde_json::to_value(Recovered::stuck(Path::new("/w"), "boom")).unwrap();
        assert_eq!(
            v,
            json!({"path": "/w", "kept": null, "error": "boom", "newer": false})
        );
    }

    /// #1444: two apps on one home, each saving its whole document. Neither loses the other's tabs, nor the ones set
    /// aside for Undo; a tab one closes stays closed.
    #[test]
    fn two_apps_on_one_home_keep_each_others_tabs_and_undo_stash() {
        let tab = |id: &str| json!({"id": id, "worktreeId": "w", "groupId": "g", "kind": "editor", "label": id});
        let start = json!({"version": 1, "tabs": [tab("t0"), tab("t1")],
            "groups": [{"id": "g", "worktreeId": "w", "activeTab": "t0", "order": ["t0", "t1"]}],
            "layouts": {"w": {"type": "leaf", "group": "g"}}, "gone": {}});
        let (_dir, p) = file(Some(start.to_string().as_bytes()));
        let (mut a, mut b) = (Held::default(), Held::default());
        let mut doc_a = load_at(&mut a, &p).doc;
        let mut doc_b = load_at(&mut b, &p).doc;
        let add = |d: &mut Value, id: &str| {
            d["tabs"].as_array_mut().unwrap().push(tab(id));
            d["groups"][0]["order"]
                .as_array_mut()
                .unwrap()
                .push(json!(id));
        };
        add(&mut doc_a, "from-a");
        doc_a["gone"]["old"] = json!({"at": 1});
        a.save(&p, &SPEC, doc_a.clone()).unwrap();
        add(&mut doc_b, "from-b");
        doc_b["tabs"].as_array_mut().unwrap().remove(1);
        b.save(&p, &SPEC, doc_b.clone()).unwrap();
        // The first app saves again, not knowing what the second did.
        add(&mut doc_a, "from-a-again");
        a.save(&p, &SPEC, doc_a).unwrap();

        let got = load_at(&mut Held::default(), &p).doc;
        let mut ids: Vec<_> = got["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap())
            .collect();
        ids.sort();
        assert_eq!(ids, ["from-a", "from-a-again", "from-b", "t0"]);
        assert_eq!(got["groups"][0]["order"].as_array().unwrap().len(), 4);
        assert_eq!(got["gone"]["old"]["at"], 1);
    }

    // The writer side: a save is a temp file renamed over the target, so a crash mid-write cannot leave the half
    // file that used to brick the app; a failed save leaves the previous file and no temp behind.
    #[test]
    fn saving_replaces_the_file_whole_and_leaves_no_temp_file() {
        let (_dir, p) = file(Some(br#"{"old":true}"#));
        let mut held = Held::default();
        load_at(&mut held, &p);
        held.save(&p, &SPEC, json!({"version": 1, "worktrees": []}))
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&p).unwrap()).unwrap(),
            json!({"version": 1, "worktrees": []})
        );
        assert_eq!(names(&p), ["workspace.json", "workspace.json.lock"]);
        let (_dir, p) = file(None);
        std::fs::create_dir_all(&p).unwrap(); // the target is a directory: the save fails
        assert!(Held::default().save(&p, &SPEC, json!({})).is_err());
        assert_eq!(
            names(&p),
            ["workspace.json", "workspace.json.lock"],
            "no temp file left behind"
        );
    }

    #[test]
    fn a_file_from_a_newer_atlas_is_left_alone_and_reported() {
        let text = br#"{"version":2,"spaces":[]}"#;
        let (_dir, p) = file(Some(text));
        let got = load_at(&mut Held::default(), &p);
        let r = got.recovered.unwrap();
        assert!(r.newer && r.kept.is_none());
        assert!(
            Held::default()
                .save(&p, &SPEC, json!({"version": 1}))
                .is_err()
        );
        assert_eq!(std::fs::read(&p).unwrap(), text);
    }
}
