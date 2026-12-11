//! What a dry run takes from the live directory, read only: the crew's settings, the policy files, one crewmate's
//! definition, limits, task log and usage, and the groups. Nothing is written to `live`, and nothing that holds a
//! secret is read (a file whose name says so is not copied).

use std::path::Path;

use atlas_core::progress::Coded;
use serde_json::{Value, json};

/// A file larger than this is not copied: a task log that big is not what a dry run is about.
const MAX_FILE: u64 = 8 << 20;

/// A name that holds, or may hold, a secret or a connection's identity.
fn withheld(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('.')
        || ["secret", "vault", "token", "key", "session", "recording"]
            .iter()
            .any(|w| n.contains(w))
}

fn copy_file(from: &Path, to: &Path) {
    if let Ok(m) = from.metadata()
        && m.is_file()
        && m.len() <= MAX_FILE
        && let Ok(data) = std::fs::read(from)
    {
        if let Some(dir) = to.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(to, data);
    }
}

/// The regular files of `from` (and of its folders, `depth` deep), unless withheld, into `to`.
fn copy_tree(from: &Path, to: &Path, depth: u32) {
    let Ok(rd) = std::fs::read_dir(from) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if withheld(&name) {
            continue;
        }
        let Ok(t) = e.file_type() else { continue };
        if t.is_file() {
            copy_file(&e.path(), &to.join(&name));
        } else if t.is_dir() && depth > 0 {
            copy_tree(&e.path(), &to.join(&name), depth - 1);
        }
    }
}

/// Copy what crewmate `id` needs from `live` into `scratch` (a directory that is a hostd directory's shape).
pub fn take(live: &Path, id: &str, scratch: &Path) -> Result<(), Coded> {
    let base = ["crew", "bots"]
        .iter()
        .map(|d| live.join(d))
        .find(|d| d.is_dir());
    let src = base.as_ref().map(|b| b.join(id)).filter(|d| d.is_dir());
    let (Some(base), Some(src)) = (base, src) else {
        return Err(super::invalid(
            "crewmate",
            format!("crewmate {id} not found in {}", live.display()),
        ));
    };
    let dst = scratch.join("crew");
    // The crewmate's own folder: its files, never its work tree, its runs, its transcripts or its secrets.
    copy_tree(&src, &dst.join(id), 0);
    // The policy files (crew, projects, crewmates).
    copy_tree(&base.join("policy"), &dst.join("policy"), 2);
    // The groups: their files, never what a group keeps in a folder (its secrets).
    copy_tree(&live.join("groups"), &scratch.join("groups"), 0);
    // The crew's settings: a paused crew would hold every event, which a rehearsal of a policy is not about.
    let mut settings = std::fs::read(live.join("crew.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or_else(|| json!({}));
    if let Some(o) = settings.as_object_mut() {
        o.insert("paused".into(), json!(false));
    }
    let _ = std::fs::write(scratch.join("crew.json"), settings.to_string());
    Ok(())
}
