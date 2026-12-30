//! `atlas work seed` prints what `scripts/wt.ts` parses (#1474).

use std::process::Command;

#[test]
fn wt_seed_reports_what_it_did_as_json_even_without_a_target() {
    let t = tempfile::tempdir().unwrap();
    let (from, to) = (t.path().join("main"), t.path().join("wt"));
    std::fs::create_dir_all(&from).unwrap();
    std::fs::create_dir_all(&to).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_atlas"))
        .args(["wt", "seed", "--from"])
        .arg(&from)
        .arg("--to")
        .arg(&to)
        .env("HOME", t.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["seeded"], serde_json::json!([]));
    assert_eq!(
        report["skipped"],
        serde_json::json!([["target", {"reason": "missing"}]])
    );
}
