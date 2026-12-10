//! An upgrade must not leave codex on the A3 rules without saying why (R16, #713). A server updated from a version
//! that never made `crew-runtime/codex-home` has an isolated codex crewmate with no sealed home: hostd makes it at
//! start (the root helper provisions it again, idempotently) and, while it cannot, the crewmate list and `info`
//! (which `atlas crew status --json` prints) name the crewmate. Real hostd, the real provisioning service over a tree
//! host (`spawn::testing`), the restart of a daemon on the same directory.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{daemon_with, hub_of};
use crate::HostClient;
use crate::crew::spawn::testing::{Rig, rig};

async fn create(client: &HostClient, kind: &str) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": format!("{kind}Mate"), "role": "r", "agent": "codex", "approval": "auto",
                   "engine": {"kind": kind}}),
        )
        .await
        .unwrap();
    v["id"].as_str().unwrap().to_string()
}

fn home_of(r: &Rig, id: &str) -> PathBuf {
    let user = crate::crew::spawn::validate::user_for(id).unwrap();
    PathBuf::from(r.setup().root)
        .join(user.trim_start_matches("atlas-cm-"))
        .join("crew-runtime")
        .join("codex-home")
}

async fn listed(client: &HostClient, id: &str) -> Value {
    let v = client.call("crewmate_list", json!({})).await.unwrap();
    v["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .cloned()
        .expect("the crewmate is listed")
}

/// Stop the daemon, change what it left on disk with `between`, start another on the same directory.
/// Stop the daemon, change what it left on disk with `between`, start another on the same directory.
/// What the phone reads (`test/permission_modes_contract_test.dart`): the fields the warning is made of, from a real list.
fn fixture(name: &str, live: &Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/mobile/test/fixtures")
        .join(name);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(live).unwrap() + "\n").unwrap();
    }
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!("{name} missing: run UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::codex_home")
    }))
    .unwrap();
    assert_eq!(
        &stored, live,
        "{name} changed: rerun with UPDATE_FIXTURES=1"
    );
}

async fn restart(client: HostClient, dir: &Path, r: &Rig, between: impl FnOnce()) -> HostClient {
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    tokio::time::sleep(Duration::from_millis(600)).await;
    between();
    daemon_with(dir, Some(r.setup())).await
}

/// `true` once `engine_unsealed` is gone from the list and from `info`.
async fn clean(client: &HostClient, id: &str) -> bool {
    listed(client, id).await.get("engine_unsealed").is_none()
        && client
            .call("info", json!({}))
            .await
            .unwrap()
            .get("engine_unsealed")
            .is_none()
}

// The upgrade: the directory the new version needs is not there. hostd makes it at start; the owner sees nothing, and
// until it is made sees the crewmate named.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_updated_without_the_codex_home_gets_it_at_hostds_start() {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon_with(&dir, Some(r.setup())).await;
    let id = create(&client, "codex").await;
    assert!(clean(&client, &id).await, "a new crewmate starts sealed");

    // What a server from before had: no such directory.
    let client = restart(client, &dir, &r, || {
        std::fs::remove_dir_all(home_of(&r, &id)).unwrap();
    })
    .await;

    let mut made = false;
    for _ in 0..100 {
        if home_of(&r, &id).join("hooks.json").is_file() && clean(&client, &id).await {
            made = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        made,
        "hostd did not make the home at start: {:?}",
        listed(&client, &id).await
    );
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(home_of(&r, &id))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o1777, 0o1770, "sticky, group-writable, nobody else");
    client.call("shutdown", json!({})).await.ok();
}

// The helper that is still the old binary cannot make it: the list and `info` say so (and say which crewmate), the
// crewmate's tasks that are not the owner's stay behind the A3 opt-in, and nothing is claimed sealed.
#[tokio::test(flavor = "multi_thread")]
async fn a_codex_home_the_helper_cannot_make_is_named_by_the_list_and_info_and_holds_unattended_tasks()
 {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon_with(&dir, Some(r.setup())).await;
    let id = create(&client, "codex").await;
    let other = create(&client, "claude").await;
    let client = restart(client, &dir, &r, || {
        // The helper cannot make a directory where a file is.
        std::fs::remove_dir_all(home_of(&r, &id)).unwrap();
        std::fs::write(home_of(&r, &id), b"").unwrap();
    })
    .await;
    let hub = hub_of(&dir).await;
    // Deterministic: the start's own repair ran or is running; this one finishes before the assertions.
    let h = hub.clone();
    tokio::task::spawn_blocking(move || crate::crew::engine::sealed_home::repair(&h))
        .await
        .unwrap();

    let c = listed(&client, &id).await;
    assert_eq!(c["engine_unsealed"], json!(true), "{c}");
    let mut payload = json!({});
    for k in ["engine", "approval_supported", "engine_unsealed", "mode"] {
        payload[k] = c[k].clone();
    }
    payload["id"] = json!("crewmate-fixture");
    super::contract::check("crewmate_unsealed.json", &payload);
    let info = client.call("info", json!({})).await.unwrap();
    assert_eq!(
        info["engine_unsealed"],
        json!({ id.clone(): "codex" }),
        "{info}"
    );
    let cm = hub.crew.store.load_crewmate(&id).unwrap();
    assert!(!crate::crew::approval::unattended_ok(&hub, &cm));
    // Another engine of the crew is not named.
    assert!(
        listed(&client, &other)
            .await
            .get("engine_unsealed")
            .is_none()
    );

    // The helper is new now: the file is gone and the next repair (a restart) makes the home.
    std::fs::remove_file(home_of(&r, &id)).unwrap();
    let h = hub.clone();
    tokio::task::spawn_blocking(move || crate::crew::engine::sealed_home::repair(&h))
        .await
        .unwrap();
    assert!(clean(&client, &id).await);
    assert!(crate::crew::approval::unattended_ok(&hub, &cm));
    client.call("shutdown", json!({})).await.ok();
}

// The Info finding of the security review of #962: the crewmate list is a read, so it never writes. A home that went missing
// after hostd started is reported by the list and made by the admission of the next unattended task, not by the list.
#[tokio::test(flavor = "multi_thread")]
async fn the_crewmate_list_reports_an_unsealed_home_and_never_makes_it() {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon_with(&dir, Some(r.setup())).await;
    let id = create(&client, "codex").await;
    let hub = hub_of(&dir).await;
    let home = home_of(&r, &id);
    std::fs::remove_dir_all(&home).unwrap();
    // The helper's directory is gone and hostd cannot make it (the layout's owner is the root helper): a list says so.
    for _ in 0..3 {
        assert_eq!(listed(&client, &id).await["engine_unsealed"], json!(true));
    }
    assert!(!home.exists(), "a list made the home");
    let cm = hub.crew.store.load_crewmate(&id).unwrap();
    assert!(!crate::crew::approval::unattended_ok_unrendered(&hub, &cm));
    assert!(
        !home.exists(),
        "the read-only admission check made the home"
    );
    client.call("shutdown", json!({})).await.ok();
}

// H2 of the security review of #962: an isolated opencode crewmate runs in a config directory hostd made (so an unattended task
// needs no opt-in there), one that is not isolated is not sealed and is not named by the list as missing one.
#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_opencode_crewmate_gets_its_config_directory_and_runs_unattended_tasks_without_the_opt_in()
 {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon_with(&dir, Some(r.setup())).await;
    let id = create(&client, "opencode").await;
    let hub = hub_of(&dir).await;
    let cm = hub.crew.store.load_crewmate(&id).unwrap();
    let config = home_of(&r, &id).parent().unwrap().join("opencode-config");
    assert!(
        config.join("opencode/opencode.json").is_file(),
        "hostd made the config at creation"
    );
    assert!(listed(&client, &id).await.get("engine_unsealed").is_none());
    assert!(crate::crew::approval::unattended_ok_unrendered(&hub, &cm));
    // Planted by the agent (here the one user stands for both): a directory the crewmate could write in is not a seal.
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o775)).unwrap();
    }
    assert!(!crate::crew::approval::unattended_ok_unrendered(&hub, &cm));
    assert_eq!(listed(&client, &id).await["engine_unsealed"], json!(true));
    client.call("shutdown", json!({})).await.ok();
}
