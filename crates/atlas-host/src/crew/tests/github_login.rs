//! The GitHub device-flow login of a crew server (`crew_github_login_start`): the `gh auth login` it starts must not
//! outlive the login. Each click of Connect used to leave its own `gh` waiting for a browser nobody would open.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

use super::fixture::daemon;

/// A `gh` that answers `--version` and, for `auth login`, records its pid, prints a device code and waits.
fn fake_gh(dir: &Path) -> std::path::PathBuf {
    let gh = dir.join("gh");
    std::fs::write(
        &gh,
        format!(
            "#!/bin/sh\ncase \"$1\" in\n--version) exit 0;;\nauth) echo $$ >> {pids}; echo '! First copy your one-time code: ABCD-1234' >&2; exec sleep 60;;\nesac\n",
            pids = dir.join("pids").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    gh
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

async fn gone(pid: &str) -> bool {
    for _ in 0..100 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_login_and_a_cancel_end_the_gh_they_replace() {
    let tmp = tempfile::tempdir().unwrap();
    *crate::crew::proc::TEST_GH_PROGRAM.lock() = Some(fake_gh(tmp.path()).display().to_string());
    let client = daemon(&tmp.path().join("hostd")).await;
    let pids = || {
        std::fs::read_to_string(tmp.path().join("pids"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };

    let first = client
        .call("crew_github_login_start", json!({}))
        .await
        .unwrap();
    assert_eq!(first["user_code"], "ABCD-1234");
    // A second Connect starts another login: the first `gh` must not stay behind it.
    client
        .call("crew_github_login_start", json!({}))
        .await
        .unwrap();
    let all = pids();
    assert_eq!(all.len(), 2, "two logins were started: {all:?}");
    assert!(gone(&all[0]).await, "the first login's gh is still running");
    assert!(alive(&all[1]), "the new login's gh was killed");

    // Cancel ends the one in progress; none in progress is not an error.
    client
        .call("crew_github_login_cancel", json!({}))
        .await
        .unwrap();
    assert!(gone(&all[1]).await, "cancel left the login's gh running");
    client
        .call("crew_github_login_cancel", json!({}))
        .await
        .unwrap();
    let poll = client
        .call("crew_github_login_poll", json!({}))
        .await
        .unwrap();
    assert_eq!(
        poll["state"], "error",
        "a cancelled login has nothing to poll"
    );

    *crate::crew::proc::TEST_GH_PROGRAM.lock() = None;
    client.call("shutdown", json!({})).await.ok();
}
