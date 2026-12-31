//! The rules of `~/.atlas/desktop/projects.json`: a list of checkouts, never two with one id, or with one root on one
//! host.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::{Fix, Spec, Unusable};

/// The format is a bare list; an object with a higher `version` is a newer Atlas's.
pub const VERSION: u64 = 1;

pub const SPEC: Spec = Spec {
    repair,
    empty: || Value::Array(Vec::new()),
    pretty: true,
};

/// `<base>/desktop/projects.json` (`base` = `~/.atlas`).
pub fn path_in(base: &Path) -> PathBuf {
    base.join("desktop").join("projects.json")
}

fn text<'a>(e: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    e.get(key).and_then(Value::as_str)
}

fn flag(e: &Map<String, Value>, key: &str) -> bool {
    e.get(key).and_then(Value::as_bool).unwrap_or_default()
}

fn has(e: &Map<String, Value>, key: &str) -> bool {
    e.get(key).is_some_and(|v| !v.is_null())
}

fn repair(doc: &mut Value) -> Result<Vec<Fix>, Unusable> {
    if let Some(v) = doc.get("version").and_then(Value::as_u64)
        && v > VERSION
    {
        return Err(Unusable::Newer(v));
    }
    let Value::Array(rows) = doc else {
        return Err(Unusable::Unreadable("expected a list of projects".into()));
    };
    let mut fixes = Vec::new();
    let mut entries: Vec<Map<String, Value>> = Vec::with_capacity(rows.len());
    for (at, row) in rows.drain(..).enumerate() {
        match row {
            Value::Object(mut e) if text(&e, "id").is_some() && text(&e, "root").is_some() => {
                mend_fields(&mut e, &mut fixes);
                entries.push(e);
            }
            _ => fixes.push(Fix::new("bad_project", format!("#{at}"))),
        }
    }
    *rows = dedupe(entries, &mut fixes)
        .into_iter()
        .map(Value::Object)
        .collect();
    Ok(fixes)
}

/// A known field with a value the app cannot read goes back to its default; unknown fields are not looked at.
fn mend_fields(e: &mut Map<String, Value>, fixes: &mut Vec<Fix>) {
    let id = text(e, "id").unwrap_or_default().to_string();
    let bad: Vec<String> = e
        .iter()
        .filter(|(k, v)| match k.as_str() {
            "pinned" | "project" => !v.is_boolean(),
            "added" => !v.is_string(),
            "parent" | "branch" | "host" => !(v.is_string() || v.is_null()),
            "port_offset" => v.as_u64().is_none_or(|n| n > u64::from(u16::MAX)),
            "order" => !v.is_null() && v.as_u64().is_none_or(|n| n > u64::from(u32::MAX)),
            _ => false,
        })
        .map(|(k, _)| k.clone())
        .collect();
    for k in bad {
        e.remove(&k);
        fixes.push(Fix::new("bad_field", format!("{id}.{k}")));
    }
    if !e.contains_key("added") {
        e.insert("added".into(), Value::String(String::new()));
        fixes.push(Fix::new("bad_field", format!("{id}.added")));
    }
}

/// The richer of two repeats stays where the first was, takes the other's pin and settings, and the other's worktrees.
fn dedupe(entries: Vec<Map<String, Value>>, fixes: &mut Vec<Fix>) -> Vec<Map<String, Value>> {
    let root = |e: &Map<String, Value>| {
        (
            text(e, "host").map(str::to_string),
            text(e, "root")
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_string(),
        )
    };
    let id = |e: &Map<String, Value>| text(e, "id").unwrap_or_default().to_string();
    let rich = |e: &Map<String, Value>| {
        (
            has(e, "identity"),
            flag(e, "pinned"),
            flag(e, "project"),
            has(e, "parent"),
            has(e, "branch"),
        )
    };
    let (mut ids, mut roots) = (HashMap::new(), HashMap::new());
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut out: Vec<Map<String, Value>> = Vec::with_capacity(entries.len());
    for e in entries {
        let key = root(&e);
        let Some(&at) = ids.get(&id(&e)).or_else(|| roots.get(&key)) else {
            ids.insert(id(&e), out.len());
            roots.insert(key, out.len());
            out.push(e);
            continue;
        };
        fixes.push(Fix::new("duplicate_project", id(&e)));
        let first = std::mem::take(&mut out[at]);
        let (mut keep, other) = if rich(&e) > rich(&first) {
            (e, first)
        } else {
            (first, e)
        };
        for flagged in ["pinned", "project"] {
            if flag(&other, flagged) {
                keep.insert(flagged.into(), Value::Bool(true));
            }
        }
        // A repeated main checkout (no parent on either side of the pair) has no branch or ports of its own.
        let main = !has(&keep, "parent") || !has(&other, "parent");
        let other_id = id(&other);
        for (k, v) in other {
            if !has(&keep, &k) {
                keep.insert(k, v);
            }
        }
        if main {
            for k in ["parent", "branch", "port_offset"] {
                keep.remove(k);
            }
        }
        if other_id != id(&keep) {
            renamed.insert(other_id, id(&keep));
        }
        ids.insert(id(&keep), at);
        roots.insert(root(&keep), at);
        out[at] = keep;
    }
    for e in &mut out {
        if let Some(to) = text(e, "parent").and_then(|p| renamed.get(p)).cloned() {
            if to == id(e) {
                e.remove("parent");
            } else {
                e.insert("parent".into(), Value::String(to));
            }
        }
    }
    out
}
