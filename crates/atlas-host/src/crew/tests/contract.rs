//! The crew contract fixtures: one folder, `testdata/crew/`, that every client reads (Atlas Desktop's bun tests and
//! Atlas Mobile's Flutter tests, by a path from their package root). The tests here write them from the real
//! serializers and compare by value; nobody edits them by hand. `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests`
//! regenerates the lot, and a run without it leaves no diff.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// `testdata/crew/<name>`.
pub(super) fn path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/crew")
        .join(name)
}

/// The committed `name`.
pub(super) fn stored(name: &str) -> Value {
    let text = std::fs::read_to_string(path(name)).unwrap_or_else(|_| {
        panic!("{name} missing: run UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests")
    });
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name} is not JSON: {e}"))
}

/// Compares `live` with the committed `name`; with `UPDATE_FIXTURES=1` the file is written first.
pub(super) fn check(name: &str, live: &Value) {
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        let file = path(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, serde_json::to_string_pretty(live).unwrap() + "\n").unwrap();
    }
    assert_eq!(
        &stored(name),
        live,
        "{name} changed: rerun with UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests"
    );
}
