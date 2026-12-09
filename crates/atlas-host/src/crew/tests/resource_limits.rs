//! CPU, disk and heavy-job limits (#710, R13) through a real hostd: which setting applies (the crewmate's, else its
//! group's, else the server's) and where it came from, what is refused, what the server says it can apply, what a
//! rolled-back hostd does to the files, and the contract the desktop and the phone read.

use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon};
use crate::HostClient;

const MIB: u64 = 1 << 20;

async fn resources(c: &HostClient, id: &str) -> Value {
    c.call("crewmate_resources", json!({"id": id}))
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_crewmates_limit_beats_its_groups_beats_the_servers_and_removing_one_falls_back() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&c, "Ana").await;

    // Nothing set: no cap (fair weights only), and a hold of 60 minutes that is Atlas's own.
    let r = resources(&c, &id).await;
    assert!(r["limits"].get("cpu_max_pct").is_none(), "{r}");
    assert_eq!(
        r["limits"]["heavy_hold_minutes"],
        json!({"value": 60, "source": "built_in"})
    );

    // The server's defaults.
    c.call(
        "crew_resources_set",
        json!({"agent_cpu_max_pct": 800, "agent_io_write_bps_max": 8 * MIB, "agent_heavy_hold_minutes": 30}),
    )
    .await
    .unwrap();
    let r = resources(&c, &id).await;
    assert_eq!(
        r["limits"]["cpu_max_pct"],
        json!({"value": 800, "source": "server"})
    );
    assert_eq!(
        r["limits"]["io_write_bps_max"],
        json!({"value": 8 * MIB, "source": "server"})
    );
    assert_eq!(
        r["limits"]["heavy_hold_minutes"],
        json!({"value": 30, "source": "server"})
    );

    // Its group's.
    let g = c
        .call("group_create", json!({"name": "Backend", "projects": []}))
        .await
        .unwrap();
    let gid = g["id"].as_str().unwrap().to_string();
    c.call("crewmate_set_group", json!({"id": id, "group": gid}))
        .await
        .unwrap();
    c.call(
        "group_update",
        json!({"id": gid, "agent_cpu_max_pct": 400, "agent_heavy_hold_minutes": 45}),
    )
    .await
    .unwrap();
    let r = resources(&c, &id).await;
    assert_eq!(
        r["limits"]["cpu_max_pct"],
        json!({"value": 400, "source": "group"})
    );
    assert_eq!(
        r["limits"]["heavy_hold_minutes"],
        json!({"value": 45, "source": "group"})
    );
    // What the group does not say comes from the server.
    assert_eq!(r["limits"]["io_write_bps_max"]["source"], "server");

    // Its own, and `0` minutes is "no limit" even over the group's 45.
    let listed = c
        .call(
            "crewmate_limits_set",
            json!({"id": id, "cpu_max_pct": 200, "heavy_hold_minutes": 0}),
        )
        .await
        .unwrap();
    assert_eq!(listed["limits"]["cpu_max_pct"], 200, "{listed}");
    let r = resources(&c, &id).await;
    assert_eq!(
        r["limits"]["cpu_max_pct"],
        json!({"value": 200, "source": "crewmate"})
    );
    assert_eq!(
        r["limits"]["heavy_hold_minutes"],
        json!({"value": 0, "source": "crewmate"})
    );

    // Taking the crewmate's own off (`0` for a cap, `-1` for the hold) puts the group's back.
    c.call(
        "crewmate_limits_set",
        json!({"id": id, "cpu_max_pct": 0, "heavy_hold_minutes": -1}),
    )
    .await
    .unwrap();
    let r = resources(&c, &id).await;
    assert_eq!(
        r["limits"]["cpu_max_pct"],
        json!({"value": 400, "source": "group"})
    );
    assert_eq!(
        r["limits"]["heavy_hold_minutes"],
        json!({"value": 45, "source": "group"})
    );
    // ...and the group's off puts the server's back; the server's off leaves none.
    c.call(
        "group_update",
        json!({"id": gid, "agent_cpu_max_pct": 0, "agent_heavy_hold_minutes": -1}),
    )
    .await
    .unwrap();
    assert_eq!(
        resources(&c, &id).await["limits"]["cpu_max_pct"]["source"],
        "server"
    );
    c.call(
        "crew_resources_set",
        json!({"agent_cpu_max_pct": 0, "agent_heavy_hold_minutes": -1}),
    )
    .await
    .unwrap();
    let r = resources(&c, &id).await;
    assert!(r["limits"].get("cpu_max_pct").is_none(), "{r}");
    assert_eq!(r["limits"]["heavy_hold_minutes"]["source"], "built_in");
    c.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_no_agent_could_run_under_is_refused_and_nothing_is_stored() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&c, "Ana").await;
    let gid = c
        .call("group_create", json!({"name": "G", "projects": []}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (cmd, args, field) in [
        (
            "crewmate_limits_set",
            json!({"id": id, "cpu_max_pct": 9}),
            "cpu_max_pct",
        ),
        (
            "crewmate_limits_set",
            json!({"id": id, "io_read_bps_max": MIB - 1}),
            "io_read_bps_max",
        ),
        (
            "crewmate_limits_set",
            json!({"id": id, "heavy_hold_minutes": 1441}),
            "heavy_hold_minutes",
        ),
        (
            "crewmate_limits_set",
            json!({"id": id, "heavy_hold_minutes": -2}),
            "heavy_hold_minutes",
        ),
        (
            "group_update",
            json!({"id": gid, "agent_cpu_max_pct": 5}),
            "agent_cpu_max_pct",
        ),
        (
            "crew_resources_set",
            json!({"agent_io_write_bps_max": 10}),
            "agent_io_write_bps_max",
        ),
    ] {
        let e = c.call(cmd, args).await.unwrap_err();
        let text = format!("{e:#}");
        assert!(text.contains(field), "{cmd}: {text}");
    }
    // A valid field next to an invalid one does not half-apply.
    c.call(
        "crewmate_limits_set",
        json!({"id": id, "heavy_hold_minutes": 20, "cpu_max_pct": 9}),
    )
    .await
    .unwrap_err();
    let r = resources(&c, &id).await;
    assert_eq!(
        r["limits"]["heavy_hold_minutes"]["source"], "built_in",
        "{r}"
    );
    c.call("shutdown", json!({})).await.ok();
}

// Without isolation (no spawn helper: a Mac, a Windows computer, a Linux server not set up with `atlas crew install`)
// nothing can apply a CPU or disk cap, and the server says so; the time limit applies everywhere.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_helper_cpu_and_disk_say_why_not_and_the_heavy_limit_still_applies() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&c, "Ana").await;
    let got = c.call("crew_resources_get", json!({})).await.unwrap();
    for kind in ["cpu", "io"] {
        assert_eq!(got["applies"][kind]["available"], false, "{got}");
        assert!(
            got["applies"][kind]["reason"]
                .as_str()
                .is_some_and(|r| !r.is_empty()),
            "{got}"
        );
    }
    assert_eq!(got["applies"]["heavy"]["available"], true);
    let r = resources(&c, &id).await;
    assert_eq!(r["applies"], got["applies"]);
    assert!(r.get("now").is_none(), "no leaf, no counters: {r}");
    let info = c.call("info", json!({})).await.unwrap();
    assert!(
        info["caps"]
            .as_array()
            .unwrap()
            .contains(&json!("crew_resources")),
        "{info}"
    );
    c.call("shutdown", json!({})).await.ok();
}

// The agent is told what it has: `my_limits` and the heavy-queue variables are built from the same numbers.
#[test]
fn a_task_of_a_crewmate_is_told_its_limits_in_the_environment_its_jobs_read() {
    use crate::crew::resources::heavy_vars;
    assert_eq!(
        heavy_vars(Some(30), Some(1_900_000_000)),
        vec![
            ("ATLAS_HEAVY_DEADLINE".to_string(), "1900000000".to_string()),
            ("ATLAS_HEAVY_MAX_RUN".to_string(), "1800".to_string()),
        ]
    );
}

// A hostd from before #710 reads `limits.json` and the group file with the keys it knows and writes them back with the
// others kept (`extra`), so the numbers survive a rollback and a redeploy of the old version.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_hostd_keeps_the_new_keys_when_it_rewrites_limits_and_the_group_file() {
    use serde::{Deserialize, Serialize};

    // What #807 wrote: the keys it knew, and the rest kept.
    #[derive(Serialize, Deserialize)]
    struct OldLimits {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        memory_max: Option<u64>,
        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    }
    #[derive(Serialize, Deserialize)]
    struct OldGroup {
        id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_memory_max: Option<u64>,
        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let cid = create_crewmate(&client, "Ana").await;
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let store = crate::crew::store::CrewStore::new(&dir);
    store
        .update_crewmate_limits(&cid, |l| {
            l.memory_max = Some(2 << 30);
            l.cpu_max_pct = Some(200);
            l.io_read_bps_max = Some(8 * MIB);
            l.heavy_hold_minutes = Some(0);
        })
        .unwrap();
    let path = store.crewmate_dir(&cid).join("limits.json");
    let old: OldLimits = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
    let after = store.crewmate_limits(&cid);
    assert_eq!(
        (
            after.cpu_max_pct,
            after.io_read_bps_max,
            after.heavy_hold_minutes
        ),
        (Some(200), Some(8 * MIB), Some(0))
    );

    let g = store.create_group("G", &[]).unwrap();
    store
        .update_group_with(
            &g.id,
            None,
            None,
            crate::crew::store::groups::GroupLimits {
                agent_cpu_max_pct: Some(Some(300)),
                agent_heavy_hold_minutes: Some(Some(15)),
                ..Default::default()
            },
        )
        .unwrap();
    let gpath = store.groups_dir().join(format!("{}.json", g.id));
    let old: OldGroup = serde_json::from_slice(&std::fs::read(&gpath).unwrap()).unwrap();
    std::fs::write(&gpath, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
    let after = store.load_group(&g.id).unwrap();
    assert_eq!(
        (after.agent_cpu_max_pct, after.agent_heavy_hold_minutes),
        (Some(300), Some(15))
    );

    // The server's file is one the older hostd never opens: it stays as it is.
    store
        .update_server_resources(|r| r.agent_cpu_max_pct = Some(500))
        .unwrap();
    assert_eq!(store.server_resources().agent_cpu_max_pct, Some(500));
}

// What the desktop and the phone read, from the real serializer: `UPDATE_FIXTURES=1 cargo test -p atlas-host
// crew::tests::resource_limits`. The reasons depend on the OS (no helper here), so the fixture keeps the shape and the
// numbers, not the sentence.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_replies_clients_read_match_the_fixture_from_the_real_serializer() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&c, "Ana").await;
    c.call(
        "crew_resources_set",
        json!({"agent_cpu_max_pct": 800, "agent_heavy_hold_minutes": 30}),
    )
    .await
    .unwrap();
    c.call(
        "crewmate_limits_set",
        json!({"id": id, "cpu_max_pct": 200, "io_read_bps_max": 8 * MIB}),
    )
    .await
    .unwrap();
    let mut crewmate = resources(&c, &id).await;
    let mut server = c.call("crew_resources_get", json!({})).await.unwrap();
    for v in [&mut crewmate, &mut server] {
        for kind in ["cpu", "io"] {
            v["applies"][kind]["reason"] = json!("<reason>");
        }
    }
    let fixture = json!({"crewmate_resources": crewmate, "crew_resources_get": server});
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/mobile/test/fixtures/crew_resources.json");
    let live = serde_json::to_string_pretty(&fixture).unwrap();
    if std::env::var("UPDATE_FIXTURES").is_ok() {
        std::fs::write(&path, &live).unwrap();
    } else {
        let stored: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect(
            "fixture missing: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::resource_limits",
        ))
        .unwrap();
        assert_eq!(
            stored, fixture,
            "the fixture is out of date: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::resource_limits"
        );
    }
    c.call("shutdown", json!({})).await.ok();
}
