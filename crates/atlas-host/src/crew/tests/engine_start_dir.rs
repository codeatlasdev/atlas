//! A crewmate's omp starts in an empty folder of hostd's and is told the project's with `--cwd`.

use std::collections::BTreeMap;

use serde_json::json;

/// A terminal or headless omp of an isolated crewmate, on a fake omp that writes where it started and with what.
#[tokio::test(flavor = "multi_thread")]
async fn an_omp_of_an_isolated_crewmate_is_started_only_by_a_helper_that_can() {
    use super::fixture::{daemon_with, lock_agent_bin, wait_task_state};
    let _bin_lock = lock_agent_bin().await;
    crate::crew::engine::set_test_engine_bin(None);
    let tmp = tempfile::tempdir().unwrap();
    let seen = tmp.path().join("seen");
    let script = format!("echo \"at=$(/bin/pwd -P) args=$*\" >> '{}'", seen.display());
    for (older, terminal) in [(false, true), (false, false), (true, true), (true, false)] {
        let _ = std::fs::remove_file(&seen);
        let r = crate::crew::spawn::testing::rig();
        r.engine("omp", &script);
        r.engine(
            "claude",
            r#"printf '{"type":"result","session_id":"s","result":"ok","is_error":false}\n'"#,
        );
        if older {
            r.server.pose_as_older();
        }
        let hostd = tmp.path().join(format!("hostd-{older}-{terminal}"));
        let client = daemon_with(&hostd, Some(r.setup())).await;
        let task = async |agent: &str, engine: bool| {
            let mut new = json!({"name": format!("A {agent}"), "role": "r", "agent": agent, "approval": "auto"});
            if engine {
                new["engine"] = json!({"kind": agent});
            }
            let id = client.call("crewmate_create", new).await.unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string();
            let t = client
                .call(
                    "crewmate_task",
                    json!({"id": id, "prompt": "hi", "source": "test"}),
                )
                .await
                .unwrap();
            (id, t["task"]["id"].as_str().unwrap().to_string())
        };
        let (id, t) = task("omp", !terminal).await;
        if older {
            let failed =
                wait_task_state(&client, &id, &t, "failed", atlas_core::scaling::HANG).await;
            assert_eq!(
                failed["error_code"], "crew.engine.helper_outdated",
                "{failed}"
            );
            assert!(
                failed["error"]
                    .as_str()
                    .unwrap()
                    .contains("atlas crew update"),
                "{failed}"
            );
            assert!(!seen.exists(), "omp was started all the same");
            // The other engines go on.
            let (id, t) = task("claude", true).await;
            wait_task_state(&client, &id, &t, "done", atlas_core::scaling::HANG).await;
        } else {
            let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
            let said = loop {
                let said = std::fs::read_to_string(&seen).unwrap_or_default();
                // Its version is asked for first, in no project.
                if let Some(run) = said.lines().find(|l| l.contains("--cwd ")) {
                    break run.to_string();
                }
                assert!(std::time::Instant::now() < deadline, "omp never started");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            };
            let root = std::fs::canonicalize(r.setup().root).unwrap();
            assert!(
                said.starts_with(&format!("at={} ", root.join(".empty").display())),
                "{said}"
            );
            let user = crate::crew::spawn::validate::user_for(&id).unwrap();
            // The crewmate's own tree: its folder for a terminal agent, a task's for an engine.
            let own =
                std::path::PathBuf::from(r.setup().root).join(user.trim_start_matches("atlas-cm-"));
            let own = format!("--cwd {}/", own.display());
            assert!(said.contains(&own), "{own} in {said}");
        }
        client.call("shutdown", json!({})).await.ok();
    }
}

/// Two starts of one crewmate: the second leaves the first one's folder in place.
#[test]
fn a_second_start_leaves_the_first_ones_folder_standing() {
    use crate::crew::engine::launch::{start_dir, start_outside};
    use std::io::Write as _;
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().into_owned();
    let mut env = BTreeMap::new();
    start_outside(&mut env, tmp.path()).unwrap();
    let mut first = std::process::Command::new("sh")
        .args(["-c", "read go; /bin/pwd -P"])
        .current_dir(start_dir(&env, &cwd))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    start_outside(&mut env, tmp.path()).unwrap();
    first.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let out = first.wait_with_output().unwrap();
    let at = String::from_utf8_lossy(&out.stdout);
    assert!(at.trim().ends_with("launch"), "{out:?}");
}

/// What is left in the folder goes; what cannot go fails the start; a link in its place is not followed.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_emptied_fails_the_start() {
    use crate::crew::engine::launch::start_outside;
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = tempfile::tempdir().unwrap();
    let (launch, theirs) = (tmp.path().join("launch"), tmp.path().join("theirs"));
    let mut env = BTreeMap::new();
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("kept"), "x").unwrap();
    std::os::unix::fs::symlink(&theirs, &launch).unwrap();
    start_outside(&mut env, tmp.path()).unwrap();
    assert!(theirs.join("kept").exists(), "a link was followed");
    assert!(launch.symlink_metadata().unwrap().is_dir());
    std::fs::write(launch.join("left"), "x").unwrap();
    start_outside(&mut env, tmp.path()).unwrap();
    assert_eq!(std::fs::read_dir(&launch).unwrap().count(), 0);
    // Root writes everywhere: nothing to see then.
    if atlas_core::sys::euid() == 0 {
        return;
    }
    std::fs::write(launch.join("left"), "x").unwrap();
    std::fs::set_permissions(&launch, std::fs::Permissions::from_mode(0o500)).unwrap();
    let said = start_outside(&mut env, tmp.path()).unwrap_err();
    std::fs::set_permissions(&launch, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(said.contains("cannot prepare the folder"), "{said}");
}
