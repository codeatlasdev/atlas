//! `atlas report` and `atlas telemetry` as a script meets them: the real binary, its own home, no network (the
//! sending switch is off and no local endpoint is given).

use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

fn atlas(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_atlas"))
        .args(args)
        .env("HOME", home)
        .env("ATLAS_HOSTD_DIR", home.join(".atlas"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env_remove(atlas_core::outbound::ENDPOINT_ENV)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn a_report_is_shown_first_sent_only_with_yes_and_kept_when_it_cannot_leave() {
    let home = tempfile::tempdir().unwrap();
    let dry = atlas(
        home.path(),
        &[
            "report",
            "--note",
            "it broke",
            "--without",
            "environment",
            "--dry-run",
            "--json",
        ],
    );
    assert_eq!(dry.status.code(), Some(0));
    let dry = json(&dry);
    assert_eq!(dry["available"], false);
    assert_eq!(dry["report"]["note"], "it broke");
    let parts = dry["report"]["parts"].as_array().unwrap();
    assert!(parts.iter().all(|p| p["id"] != "environment"), "{dry}");
    assert!(
        !home.path().join(".atlas/reports").exists(),
        "a dry run writes nothing"
    );

    let unasked = atlas(home.path(), &["report", "--note", "it broke"]);
    assert_eq!(unasked.status.code(), Some(2), "nobody to ask, so nothing");

    let sent = atlas(
        home.path(),
        &["report", "--note", "it broke", "--yes", "--json"],
    );
    assert_eq!(sent.status.code(), Some(1));
    let sent = json(&sent);
    assert_eq!(sent["status"], "not_sent");
    assert_eq!(sent["reason"], "disabled");
    assert!(Path::new(sent["file"].as_str().unwrap()).is_file());

    let nothing = atlas(home.path(), &["report", "--yes"]);
    assert_eq!(nothing.status.code(), Some(1), "no crash and no sentence");
}

#[test]
fn the_signal_is_off_until_turned_on_and_off_forgets_the_id() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = atlas(home.path(), args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        json(&out)
    };
    assert_eq!(run(&["telemetry", "status", "--json"])["enabled"], false);
    let dry = run(&["telemetry", "on", "--dry-run", "--json"]);
    assert_eq!(dry["wouldChange"], true);
    assert_eq!(run(&["telemetry", "status", "--json"])["enabled"], false);

    assert_eq!(run(&["telemetry", "on", "--json"])["changed"], true);
    assert_eq!(run(&["telemetry", "on", "--json"])["changed"], false);
    let shown = run(&["telemetry", "show", "--json"]);
    let mut fields: Vec<&str> = shown
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "arch",
            "channel",
            "id",
            "milestones",
            "os",
            "schema",
            "version"
        ]
    );
    assert_eq!(shown["id"].as_str().unwrap().len(), 32);

    run(&["telemetry", "off", "--json"]);
    assert_eq!(
        run(&["telemetry", "show", "--json"])["id"],
        atlas_core::usage::NO_ID
    );
}

/// The milestone comes from the runtime itself, not from the command that shows it.
#[cfg(unix)]
#[test]
fn a_stack_that_came_up_is_the_only_thing_the_signal_learns_from_a_run() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("acme-billing");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(
        project.join("atlas.yaml"),
        "name: acme-billing\nservices:\n  api:\n    command: sleep 60\n",
    )
    .unwrap();
    assert_eq!(
        atlas(home.path(), &["telemetry", "on"]).status.code(),
        Some(0)
    );
    let ran = atlas(
        home.path(),
        &["dev", "--ci", "--dir", project.to_str().unwrap()],
    );
    assert_eq!(
        ran.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let shown = atlas(home.path(), &["telemetry", "show", "--json"]);
    assert_eq!(
        json(&shown)["milestones"],
        serde_json::json!(["project_added", "stack_healthy"])
    );
    assert!(!String::from_utf8_lossy(&shown.stdout).contains("acme"));
}
