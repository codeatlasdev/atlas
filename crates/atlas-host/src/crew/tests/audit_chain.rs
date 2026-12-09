//! The tamper evidence of the audit (R14, #711) through a real hostd: `crew_audit_verify`, `crew_audit_head` with the
//! pins a client keeps, `crew_audit_key`, the capability, the phone scopes and the agent's refusal. The chain itself
//! is tested at the writer (`crew::audit::chain_tests`) and in `atlas_core::audit_chain`.
//!
//! Contract with the clients: the real replies are the fixtures `apps/desktop/src/lib/__fixtures__/crew-audit-chain.json`
//! and `apps/mobile/test/fixtures/crew_audit_chain.json`. Regenerate:
//! `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::audit_chain`.

use std::path::Path;

use atlas_core::audit_chain as ac;
use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon};
use crate::HostClient;
use crate::mobile::{Scope, required_scope};
use crate::protocol::HostCmd;

fn code_of(e: &anyhow::Error) -> String {
    e.chain()
        .find_map(|c| c.downcast_ref::<atlas_core::progress::Coded>())
        .map(|c| c.code.to_string())
        .unwrap_or_else(|| format!("not coded: {e:#}"))
}

/// Fixed ids, times and hashes, so the fixture is the same on every run (the shape is what the clients read).
fn pin_values(v: &mut Value, id: &str) {
    match v {
        Value::String(s) => {
            *s = s.replace(id, "crewmate-1");
            if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
                *s = "0123456789abcdef".repeat(4);
            } else if s.starts_with("SHA256:") {
                *s = "SHA256:fixture".into();
            } else if s.starts_with("-----BEGIN SSH SIGNATURE-----") {
                *s = "-----BEGIN SSH SIGNATURE-----\nfixture\n-----END SSH SIGNATURE-----\n".into();
            } else if s.starts_with("ssh-ed25519 ") {
                *s = "ssh-ed25519 AAAAfixture atlas-audit".into();
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| pin_values(x, id)),
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if matches!(k.as_str(), "ts" | "created_at" | "retired_at") && x.is_number() {
                    *x = json!(1_700_000_000);
                } else {
                    pin_values(x, id);
                }
            }
        }
        _ => {}
    }
}

fn write_fixture(live: &Value, paths: &[&str]) {
    for rel in paths {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../")
            .join(rel);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, serde_json::to_string_pretty(live).unwrap() + "\n").unwrap();
        }
        let stored: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!("{rel} missing: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::audit_chain")
        }))
        .unwrap();
        assert_eq!(&stored, live, "{rel} changed: rerun with UPDATE_FIXTURES=1");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chain_commands_verify_sign_and_check_the_pins_a_client_keeps() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Chain").await;
    for k in ["A_KEY", "B_KEY", "C_KEY"] {
        client
            .call(
                "crewmate_secret_set",
                json!({"id": id, "key": k, "value": "x-secret-value"}),
            )
            .await
            .unwrap();
    }
    let info = client.call("info", json!({})).await.unwrap();
    assert!(
        info["caps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "crew_audit_chain")
    );

    // Verify: the crew-wide log, the phones' and the crewmate's, every chain intact from its first line.
    let verify = client.call("crew_audit_verify", json!({})).await.unwrap();
    let logs = verify["logs"].as_array().unwrap();
    let names: Vec<&str> = logs.iter().map(|l| l["log"].as_str().unwrap()).collect();
    assert!(
        names.contains(&"crew") && names.contains(&format!("crewmate:{id}").as_str()),
        "{names:?}"
    );
    for l in logs {
        // The phones' log has no line until a phone commands something.
        if l["log"] == "mobile" {
            assert_eq!(l["report"]["status"], "empty");
            continue;
        }
        assert_eq!(l["report"]["status"], "ok", "{l}");
        assert_eq!(l["report"]["complete_from_start"], true);
    }
    let one = client
        .call("crew_audit_verify", json!({"id": id}))
        .await
        .unwrap();
    assert_eq!(one["logs"].as_array().unwrap().len(), 1);
    assert!(one["logs"][0]["report"]["lines"].as_u64().unwrap() >= 3);

    // The heads are signed by the key the server publishes, and only that key.
    let key = client.call("crew_audit_key", json!({})).await.unwrap();
    let blob = atlas_core::sshsig::blob_of_line(key["public"].as_str().unwrap()).unwrap();
    let log = format!("crewmate:{id}");
    let head = client
        .call("crew_audit_head", json!({"logs": ["crew", log]}))
        .await
        .unwrap();
    for h in head["heads"].as_array().unwrap() {
        let payload = crate::crew::audit::head_payload(
            h["log"].as_str().unwrap(),
            h["seq"].as_u64().unwrap(),
            h["hash"].as_str().unwrap(),
            h["ts"].as_u64().unwrap(),
        );
        assert_eq!(
            atlas_core::sshsig::verify_with(
                &blob,
                ac::NS_HEAD,
                payload.as_bytes(),
                h["sig"].as_str().unwrap()
            ),
            Ok(()),
            "{h}"
        );
        assert_eq!(h["key_id"], key["key_id"]);
    }
    // The seed of the key is in no reply.
    let keyfile: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("audit-key.json")).unwrap())
            .unwrap();
    let seed = keyfile["keys"][0]["seed"].as_str().unwrap();
    for reply in [&verify, &head, &key] {
        assert!(!reply.to_string().contains(seed));
    }

    // A client's pins: the heads it was given come back as `ok`, also after the log grew.
    let pins: Vec<Value> = head["heads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| json!({"log": h["log"], "seq": h["seq"], "hash": h["hash"]}))
        .collect();
    client
        .call(
            "crewmate_secret_set",
            json!({"id": id, "key": "D_KEY", "value": "x-secret-value"}),
        )
        .await
        .unwrap();
    let again = client
        .call("crew_audit_head", json!({"logs": ["crew"], "pins": pins}))
        .await
        .unwrap();
    assert!(
        again["pins"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["status"] == "ok"),
        "{again}"
    );
    // The server's tail is cut behind hostd's back: the pin says so, which the chain alone cannot.
    let crew_log = dir.join("crew-audit.jsonl");
    let text = std::fs::read_to_string(&crew_log).unwrap();
    let kept: Vec<&str> = text.lines().take(1).collect();
    std::fs::write(&crew_log, format!("{}\n", kept.join("\n"))).unwrap();
    let cut = client
        .call("crew_audit_head", json!({"logs": ["crew"], "pins": pins}))
        .await
        .unwrap();
    let crew_pin = cut["pins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["log"] == "crew")
        .unwrap();
    assert_eq!(crew_pin["status"], "shorter", "{cut}");

    // Contract: the clients read these replies.
    let mut fixture = json!({"verify": one, "head": head, "key": key});
    pin_values(&mut fixture, &id);
    write_fixture(
        &fixture,
        &[
            "apps/desktop/src/lib/__fixtures__/crew-audit-chain.json",
            "apps/mobile/test/fixtures/crew_audit_chain.json",
        ],
    );

    // An agent's own connection reads, verifies and discloses nothing about the record of itself.
    let own = HostClient::connect_dir(&dir, &format!("crewmate:{id}"))
        .await
        .unwrap();
    for (cmd, args) in [
        ("crew_audit_verify", json!({})),
        ("crew_audit_head", json!({})),
        ("crew_audit_key", json!({})),
    ] {
        let e = own.call(cmd, args).await.unwrap_err();
        assert_eq!(code_of(&e), "crew.audit.forbidden", "{cmd}");
    }
    client.call("shutdown", json!({})).await.ok();
}

// A phone may read all three (and no export command exists for it to be refused).
#[test]
fn the_phone_reads_the_chain_commands_and_the_old_audit_commands_keep_their_scope() {
    for cmd in ["crew_audit_verify", "crew_audit_head", "crew_audit_key"] {
        let c = HostCmd::crew_inner(cmd, &json!({})).unwrap();
        assert_eq!(required_scope(&c), Ok(Scope::Read), "{cmd}");
    }
}
