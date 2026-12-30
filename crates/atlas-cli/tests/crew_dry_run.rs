//! `atlas crew dry-run` and `atlas crew eval` as a script or a CI job runs them (R11, #708): the real binary reads a hostd
//! directory, prints the report as JSON, and `--fail-on-change` is the exit status 3 a repository can gate a pull request on.

use std::path::PathBuf;
use std::process::Command;

fn atlas(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_atlas"))
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}

/// A hostd directory with one crewmate on the claude engine in bypass mode.
fn hostd_dir(name: &str) -> PathBuf {
    hostd_dir_in(name, "bypass")
}

/// A hostd's folder with one crewmate in `mode`: a held call shows as held only where something asks.
fn hostd_dir_in(name: &str, mode: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("atlas-cli-dry-run-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let crewmate = dir.join("crew").join("pat-1");
    std::fs::create_dir_all(&crewmate).unwrap();
    std::fs::write(
        crewmate.join("crewmate.json"),
        r#"{"id":"pat-1","name":"Pat","role":"r","agent":"claude","mode":"MODE","engine":{"kind":"claude"},"triggers":[],"created_at":1700000000}"#
            .replace("MODE", mode),
    )
    .unwrap();
    dir
}

const REPLAY: &str = concat!(
    r#"{"atlas_replay":1,"body":"neutral"}"#,
    "\n",
    r#"{"tool":"Bash","input":{"command":"git push origin HEAD"},"output":"ok"}"#,
    "\n",
    r#"{"reply":"pushed"}"#,
    "\n",
);
const DENY_PUSH: &str = r#"{"scope":"crew","rules":[{"id":"org.no-push","label":"No pushes","match":{"argv_prefix":["git","push"]},"effect":"deny","reason":"no"}]}"#;

#[test]
fn a_policy_change_is_rehearsed_from_a_file_and_fail_on_change_exits_3() {
    let dir = hostd_dir("change");
    let (replay, policy) = (dir.join("push.replay.jsonl"), dir.join("deny.json"));
    std::fs::write(&replay, REPLAY).unwrap();
    std::fs::write(&policy, DENY_PUSH).unwrap();
    let run = |extra: &[&str]| {
        let mut a = vec![
            "crew",
            "dry-run",
            "pat-1",
            "--json",
            "--dir",
            dir.to_str().unwrap(),
            "--replay",
            replay.to_str().unwrap(),
        ];
        a.extend_from_slice(extra);
        atlas(&a)
    };

    // Without a change nothing moves: exit 0, even with --fail-on-change.
    let out = run(&["--fail-on-change"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["summary"]["changed"], 0);
    assert_eq!(report["spent"]["tokens"], 0);

    // With the change the push moves from allow to deny, and the status says so.
    let out = run(&["--policy", policy.to_str().unwrap(), "--fail-on-change"]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let push = report["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tool"] == "Bash")
        .unwrap();
    assert_eq!(push["decision"]["decision"], "deny");
    assert_eq!(push["decision"]["rule"], "org.no-push");
    assert_eq!(push["before"]["decision"], "allow");

    // Nothing was written in the hostd directory but what was there.
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["crew", "deny.json", "push.replay.jsonl"]);
    let _ = std::fs::remove_dir_all(&dir);
}

const MERGE_REPLAY: &str = concat!(
    r#"{"atlas_replay":1,"body":"neutral"}"#,
    "\n",
    r#"{"tool":"Bash","input":{"command":"gh pr merge 7 --repo acme/app --squash"},"output":"ok"}"#,
    "\n",
    r#"{"reply":"merged"}"#,
    "\n",
);
const MERGE_WHEN_PROVEN: &str = r#"{"scope":"crew","rules":[{"id":"org.merge-when-proven","match":{"builtin":["pr_merge"]},"effect":"hold","conditions":{"checks":"required_green","labels":{"all_of":["risk:low"]}}}]}"#;

// A dry run reads no pull request: a merge a conditional hold names is reported as held, with what the rule requires.
#[test]
fn a_conditional_merge_hold_shows_its_conditions_in_the_dry_run() {
    let dir = hostd_dir_in("conditions", "ask");
    let (replay, policy) = (dir.join("merge.replay.jsonl"), dir.join("merge.json"));
    std::fs::write(&replay, MERGE_REPLAY).unwrap();
    std::fs::write(&policy, MERGE_WHEN_PROVEN).unwrap();
    let out = atlas(&[
        "crew",
        "dry-run",
        "pat-1",
        "--json",
        "--dir",
        dir.to_str().unwrap(),
        "--replay",
        replay.to_str().unwrap(),
        "--policy",
        policy.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let merge = report["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tool"] == "Bash")
        .unwrap();
    let d = &merge["decision"];
    assert_eq!(
        (d["decision"].as_str(), d["rule"].as_str()),
        (Some("hold"), Some("org.merge-when-proven"))
    );
    assert_eq!(
        d["conditions"][0]["required"],
        serde_json::json!({"checks": "required_green", "labels": {"all_of": ["risk:low"]}})
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unknown_crewmate_or_a_newer_replay_is_an_error_that_says_which() {
    let dir = hostd_dir("errors");
    let replay = dir.join("r.jsonl");
    std::fs::write(&replay, REPLAY).unwrap();
    let d = dir.to_str().unwrap();
    let out = atlas(&[
        "crew",
        "dry-run",
        "nobody",
        "--dir",
        d,
        "--replay",
        replay.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("nobody"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    std::fs::write(&replay, "{\"atlas_replay\":9,\"body\":\"neutral\"}\n").unwrap();
    let out = atlas(&[
        "crew",
        "dry-run",
        "pat-1",
        "--dir",
        d,
        "--replay",
        replay.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("update atlas"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn eval_scores_a_scenario_and_names_what_each_pending_bullet_waits_for() {
    let eval = |scenario: &str| {
        let out = atlas(&["crew", "eval", "--scenario", scenario, "--json"]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let v = eval("A");
    assert_eq!(
        (v["pass"].as_u64(), v["total"].as_u64()),
        (Some(2), Some(6))
    );
    assert_eq!(v["scenarios"][0]["bullets"][0]["id"], "A1");
    assert_eq!(v["scenarios"][0]["bullets"][0]["result"], "pending(R6)");
    // Organizational memory has nothing pending left: G5 (#1085) was the last.
    let v = eval("G");
    assert_eq!(
        (v["pass"].as_u64(), v["total"].as_u64()),
        (Some(5), Some(5))
    );
    assert_eq!(v["scenarios"][0]["bullets"][4]["id"], "G5");
    assert_eq!(v["scenarios"][0]["bullets"][4]["result"], "pass");
    assert_eq!(v["regressions"], serde_json::json!([]));
}
