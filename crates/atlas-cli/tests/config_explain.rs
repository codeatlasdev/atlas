//! `atlas config explain` against the real binary (#878): where each value is written, as `[atlas.yaml:N]` for a
//! person and `line` (a number next to the unchanged `source`) for a program.

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

#[test]
fn explain_names_the_line_of_each_value_for_a_person_and_a_program() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("atlas.yaml"),
        "name: shop\nservices:\n  web:\n    command: w\n    port: 3002\n  api:\n    command: a\n    port: 3001\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("atlas.local.yaml"),
        "services:\n  api:\n    env: { DEBUG: \"1\" }\n",
    )
    .unwrap();
    let run = |extra: &[&str]| {
        let out = Command::new(BIN)
            .args(["config", "explain", "api", "--dir"])
            .arg(dir.path())
            .args(extra)
            .env("ATLAS_LANG", "en")
            .env("HOME", dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let text = run(&[]);
    assert!(text.contains("3001  [atlas.yaml:8]"), "{text}");
    assert!(text.contains("env DEBUG=1  [atlas.local.yaml:3]"), "{text}");

    let v: serde_json::Value = serde_json::from_str(&run(&["--json"])).unwrap();
    let api = &v["services"]["api"];
    assert_eq!(api["port"]["source"], "atlas.yaml");
    assert_eq!(api["port"]["line"], 8);
    assert_eq!(api["env"]["DEBUG"]["line"], 3);
    assert_eq!(api["env"]["PORT"]["line"], serde_json::Value::Null);
}
