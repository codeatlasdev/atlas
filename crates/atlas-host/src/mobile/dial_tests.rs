//! A desktop that pairs with a real hostd over iroh (`mobile::dial`): the link it reads, the pairing, a call, a refusal
//! by scope, and a revoke. The daemon is the real one (`serve_with` on a temp dir), the client is the code Atlas
//! Desktop uses.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::dial::{DialKind, Dialer, Ended, PairLink, Target};
use super::tests::{daemon, pair_start};
use crate::HostClient;

const NODE: &str = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";

fn node_id() -> String {
    iroh::SecretKey::generate().public().to_string()
}

/// The link as hostd writes it (`pair_url` of a real `mobile_pair_start` reply shape), read by the desktop's parser.
#[test]
fn the_link_a_server_writes_is_the_link_the_desktop_reads() {
    let node = node_id();
    let start = json!({
        "node_id": node, "code": "012345", "expires_in_s": 120,
        "addrs": ["192.168.68.50:4433", "[2606:4700::1]:4434"],
        "relay_url": "https://euc1-1.relay.n0.iroh.iroh.link./",
        "hostname": "crew box",
    });
    let url = super::pair_url(&start).unwrap();
    let link = PairLink::parse(&format!("  {url}\n")).unwrap();
    assert_eq!(link.target.node, node);
    assert_eq!(link.code, "012345");
    assert_eq!(link.name.as_deref(), Some("crew box"));
    assert_eq!(
        link.target.addrs,
        ["192.168.68.50:4433", "[2606:4700::1]:4434"]
    );
    assert_eq!(
        link.target.relay.as_deref(),
        Some("https://euc1-1.relay.n0.iroh.iroh.link./")
    );
}

#[test]
fn what_is_not_a_pairing_link_says_so_and_a_code_needs_six_digits() {
    for bad in [
        "",
        "012345",
        "https://example.com/pair?node=x&code=012345",
        "atlas-mobile://other?node=x&code=012345",
        &format!("atlas-mobile://pair?node={NODE}"),
        "atlas-mobile://pair?node=nope&code=012345",
        &format!("atlas-mobile://pair?node={NODE}&code=12345"),
    ] {
        let e = PairLink::parse(bad).unwrap_err();
        assert_eq!(e.kind, DialKind::BadLink, "{bad:?}: {e}");
    }
    // A server id and a code typed apart, in whatever case and spacing a person types them.
    let l = PairLink::from_code(&NODE.to_ascii_uppercase(), " 012 345 ").unwrap();
    assert_eq!((l.target.node.as_str(), l.code.as_str()), (NODE, "012345"));
    assert!(l.target.addrs.is_empty() && l.target.relay.is_none());
    for bad in ["12345", "1234567", "12a456", ""] {
        assert_eq!(
            PairLink::from_code(NODE, bad).unwrap_err().kind,
            DialKind::BadLink
        );
    }
}

// Regression: #1452. A port mapper on the router gave a loopback-only gateway a public address, which then
// replaced the loopback ones in the link: a dial from the same machine got no answer.
#[tokio::test]
async fn a_loopback_gateway_publishes_only_loopback_whatever_else_the_endpoint_learns() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    pair_start(&owner).await;
    let hub = crate::crew::tests::fixture::hub_of(tmp.path()).await;
    let ep = hub.mobile.endpoint().unwrap();
    let outside: std::net::SocketAddr = "203.0.113.7:4433".parse().unwrap();
    ep.add_external_addr(outside).await;
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        while !ep.addr().ip_addrs().any(|a| *a == outside) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the endpoint takes the address");

    let addrs: Vec<std::net::SocketAddr> =
        serde_json::from_value(hub.mobile.reach()["addrs"].clone()).unwrap();
    assert!(
        !addrs.is_empty() && addrs.iter().all(|a| a.ip().is_loopback()),
        "published {addrs:?}"
    );
    owner.call("shutdown", json!({})).await.ok();
}

fn link_of(start: &Value) -> PairLink {
    PairLink::parse(&super::pair_url(start).unwrap()).unwrap()
}

async fn device_of(owner: &HostClient, node: &str) -> Value {
    owner.call("mobile_devices", json!({})).await.unwrap()["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["node_id"] == node)
        .cloned()
        .expect("the device is listed")
}

/// Pair, call, refused by scope with the scope's name, revoke: the live link ends as "removed" within two seconds, the
/// next connect is refused as "not paired", and a new code pairs the same key again.
#[tokio::test]
async fn a_desktop_pairs_calls_is_refused_by_scope_and_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    let start = pair_start(&owner).await;
    let link = link_of(&start);
    let dialer = Dialer::new(iroh::SecretKey::generate()).offline();
    let node = dialer.node_id();

    // A wrong code is refused by what it is, and does not pair.
    let mut wrong = link.clone();
    wrong.code = "000000".into();
    if wrong.code == link.code {
        wrong.code = "000001".into();
    }
    let e = dialer.pair(&wrong, "Luan's Mac").await.err().unwrap();
    assert_eq!(e.kind, DialKind::BadCode, "{e}");

    let l = dialer.pair(&link, "Luan's Mac").await.unwrap();
    // The server knows it as a desktop, with the name it gave, and it lists the crewmates (`read`).
    let d = device_of(&owner, &node).await;
    assert_eq!(d["kind"], "desktop");
    assert_eq!(d["name"], "Luan's Mac");
    assert_eq!(d["connected"], true);
    assert!(
        l.info["caps"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c == "crew"))
    );
    l.client.call("crewmate_list", json!({})).await.unwrap();

    // The owner narrows it to view only: a change is refused with the scope's name, as a code the desktop renders.
    owner
        .call(
            "mobile_set_scopes",
            json!({"node_id": node, "scopes": ["read"]}),
        )
        .await
        .unwrap();
    let e = l
        .client
        .call(
            "crewmate_create",
            json!({"name": "n", "role": "r", "agent": "claude"}),
        )
        .await
        .unwrap_err();
    let coded = e
        .downcast_ref::<atlas_core::progress::Coded>()
        .expect("a coded refusal");
    assert_eq!(coded.code, "device.forbidden");
    assert_eq!(coded.args["scope"], "act");
    assert_eq!(coded.message, "forbidden: act");
    assert_eq!(
        super::dial::scopes_of(&l.read_device().await.unwrap()),
        ["read"]
    );

    // Revoke: the live link says "removed" at once, not "lost".
    let started = Instant::now();
    owner
        .call("mobile_revoke", json!({"node_id": node}))
        .await
        .unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(2), l.ended())
        .await
        .expect("the connection drops within 2 s of the revoke");
    assert_eq!(ended, Ended::Removed);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(l.client.call("crewmate_list", json!({})).await.is_err());

    // Coming back is refused as removed, not as "can't reach".
    let e = dialer.connect(&link.target).await.err().unwrap();
    assert_eq!(e.kind, DialKind::Removed, "{e}");

    // A new code pairs the same key again, and then a plain connect works.
    let start = pair_start(&owner).await;
    dialer.pair(&link_of(&start), "Luan's Mac").await.unwrap();
    let again = dialer.connect(&link.target).await.unwrap();
    assert_eq!(
        super::dial::scopes_of(again.device.as_ref().unwrap()).len(),
        5
    );
    owner.call("shutdown", json!({})).await.ok();
}

/// A desktop paired over iroh is a device like a phone: handed to a member it is held to that member's role, twice. Assigning
/// narrows its scopes to the ceiling of the role (a viewer's desktop keeps `read`, so a change is `device.forbidden`), and
/// what the scopes let through is decided by the role table (an operator's desktop may act, but managing secrets is the owner's:
/// `crew.member.forbidden`, naming the role).
#[tokio::test]
async fn a_members_desktop_gets_that_members_role() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;

    let mut desktops = Vec::new();
    for role in ["viewer", "operator"] {
        let start = pair_start(&owner).await;
        let dialer = Dialer::throwaway();
        let node = dialer.node_id();
        let l = dialer
            .pair(&link_of(&start), "Atlas Desktop on luan")
            .await
            .unwrap();
        // Unassigned it is the owner's: every scope a pairing gives.
        assert_eq!(
            super::dial::scopes_of(&l.read_device().await.unwrap()).len(),
            5
        );
        let id = owner
            .call("member_add", json!({"name": role, "role": role}))
            .await
            .unwrap()["member"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        owner
            .call("member_assign", json!({"id": id, "node_id": node}))
            .await
            .unwrap();
        let d = device_of(&owner, &node).await;
        assert_eq!(
            (d["kind"].as_str(), d["member"].as_str()),
            (Some("desktop"), Some(id.as_str())),
            "{d}"
        );
        desktops.push((role, l, node, dialer));
    }
    let coded = |e: anyhow::Error| {
        e.downcast_ref::<atlas_core::progress::Coded>()
            .expect("a coded refusal")
            .clone()
    };

    // The viewer's desktop reads the crew; a change is refused by its scopes, narrowed to the role's ceiling.
    let (_, viewer, ..) = &desktops[0];
    assert_eq!(
        super::dial::scopes_of(&viewer.read_device().await.unwrap()),
        ["read"]
    );
    viewer
        .client
        .call("crewmate_list", json!({}))
        .await
        .unwrap();
    let c = coded(
        viewer
            .client
            .call(
                "crewmate_create",
                json!({"name": "n", "role": "r", "agent": "claude"}),
            )
            .await
            .unwrap_err(),
    );
    assert_eq!(
        (c.code, &c.args["scope"]),
        ("device.forbidden", &json!("act")),
        "{c:?}"
    );

    // The operator's desktop may act (its scopes allow `group_secret_delete`), and the role table refuses it by name.
    let (_, operator, ..) = &desktops[1];
    assert!(
        super::dial::scopes_of(&operator.read_device().await.unwrap()).contains(&"act".to_string())
    );
    let c = coded(
        operator
            .client
            .call("group_secret_delete", json!({"id": "g", "key": "K"}))
            .await
            .unwrap_err(),
    );
    assert_eq!(c.code, "crew.member.forbidden", "{c:?}");
    assert_eq!(c.args["role"], "operator", "{c:?}");
    assert_eq!(c.args["ability"], "secrets", "{c:?}");
    assert!(c.message.contains("operator"), "{c:?}");
    owner.call("shutdown", json!({})).await.ok();
}

/// A server that is not there is "can't reach"; a connection that ends for any reason but the revoke is "lost", never
/// "removed" (the desktop retries the one and gives up the other).
#[tokio::test]
async fn an_absent_server_is_unreachable_and_a_lost_connection_is_not_a_removal() {
    use tokio::io::{AsyncBufReadExt, BufReader};

    let dialer = Dialer::new(iroh::SecretKey::generate())
        .offline()
        .with_deadline(Duration::from_secs(2));
    let nobody = Target {
        node: node_id(),
        addrs: vec!["127.0.0.1:9".into()],
        relay: None,
    };
    let e = dialer.connect(&nobody).await.err().unwrap();
    assert_eq!(e.kind, DialKind::Unreachable, "{e}");

    // A server that answers `info` and `pair`, then closes with a code that is not the revoke's.
    let key = iroh::SecretKey::generate();
    let builder = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(key.clone())
        .alpns(vec![super::ALPN.to_vec()]);
    let ep = super::loopback_only(builder).unwrap().bind().await.unwrap();
    let addrs: Vec<String> = ep.bound_sockets().iter().map(|s| s.to_string()).collect();
    let server = ep.clone();
    tokio::spawn(async move {
        let conn = server.accept().await.unwrap().await.unwrap();
        let (mut send, recv) = conn.accept_bi().await.unwrap();
        let mut lines = BufReader::new(recv).lines();
        for _ in 0..2 {
            let line = lines.next_line().await.unwrap().unwrap();
            let id = serde_json::from_str::<Value>(&line).unwrap()["id"].clone();
            let reply = json!({"id": id, "ok": true, "data": {"device": {"scopes": ["read"]}}});
            send.write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        }
        conn.close(7u32.into(), b"going away");
        std::future::pending::<()>().await;
    });
    let target = Target {
        node: key.public().to_string(),
        addrs,
        relay: None,
    };
    let l = dialer.connect(&target).await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), l.ended())
        .await
        .unwrap();
    assert!(matches!(ended, Ended::Lost(_)), "{ended:?}");
}

// A crew server reached over iroh is as real as one over ssh. The child below is this test as an agent instance.
#[tokio::test]
async fn an_agent_instance_does_not_dial_a_server_it_was_not_given() {
    if std::env::var_os("ATLAS_TEST_DIAL_CHILD").is_some() {
        let link = PairLink::from_code(NODE, "012345").unwrap();
        let dialer = Dialer::throwaway().offline();
        let e = dialer.pair(&link, "test").await.map(|_| ()).unwrap_err();
        println!("dial said: {}", e.detail);
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "--nocapture",
            "mobile::dial_tests::an_agent_instance_does_not_dial_a_server_it_was_not_given",
        ])
        .env("ATLAS_TEST_DIAL_CHILD", "1")
        .env("ATLAS_AGENT", "1")
        .env_remove("ATLAS_AGENT_SSH_ALLOW")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("this is an agent instance"), "{said}");
}
