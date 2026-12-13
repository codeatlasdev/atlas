//! The tamper evidence of the audit (R14, #711) through a real hostd: `crew_audit_verify`, `crew_audit_head` with the
//! pins a client keeps, `crew_audit_key`, the capability, the phone scopes and the agent's refusal. The chain itself
//! is tested at the writer (`crew::audit::chain_tests`) and in `atlas_core::audit_chain`.
//!
//! Contract with the clients: the real replies are the fixture `testdata/crew/crew_audit_chain.json`. Regenerate:
//! `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::audit_chain`.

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
    // Every pin of every log in one call, each with the lines a client checks by itself (L6, M2).
    client
        .call(
            "crewmate_secret_set",
            json!({"id": id, "key": "E_KEY", "value": "x-secret-value"}),
        )
        .await
        .unwrap();
    let batched = client
        .call("crew_audit_head", json!({"all": true, "pins": pins}))
        .await
        .unwrap();
    let names: Vec<&str> = batched["heads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["log"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"crew") && names.contains(&log.as_str()),
        "{names:?}"
    );
    for p in batched["pins"].as_array().unwrap() {
        let pin = ac::Pin {
            log: p["log"].as_str().unwrap().into(),
            seq: p["seq"].as_u64().unwrap(),
            hash: pins.iter().find(|x| x["log"] == p["log"]).unwrap()["hash"]
                .as_str()
                .unwrap()
                .into(),
        };
        let h = batched["heads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["log"] == p["log"])
            .unwrap();
        let head = ac::Head {
            seq: h["seq"].as_u64().unwrap(),
            hash: h["hash"].as_str().unwrap().into(),
        };
        let lines: Vec<String> = p["proof"]["lines"]
            .as_array()
            .map(|a| a.iter().map(|l| l.as_str().unwrap().to_string()).collect())
            .unwrap_or_default();
        assert_eq!(
            ac::check_proof(&pin, &lines, p["proof"]["truncated"] == true, &head),
            ac::Proof::Done(ac::PinStatus::Ok),
            "{p}"
        );
    }
    // Contract for the clients' own proof check: real lines of a real log, their clock pinned and the chain recomputed
    // with the writer's own hash, so the file is the same on every run and every link in it is valid.
    {
        let first = batched["pins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["proof"]["lines"].as_array().is_some_and(|l| l.len() >= 2))
            .expect("a pin whose log moved");
        let lines: Vec<String> = first["proof"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap().to_string())
            .collect();
        let (mut prev, mut out) = ("0".repeat(64), vec![]);
        for (i, l) in lines.iter().enumerate() {
            let mut e: Value = serde_json::from_str(l).unwrap();
            e["ts"] = json!(1_700_000_000 + i as u64);
            e["seq"] = json!(5 + i as u64);
            e["crewmate_id"] = json!("crewmate-1");
            e["prev_hash"] = json!(prev);
            // Keys sorted: the file does not depend on serde_json's `preserve_order` (another crate of the workspace may turn it on).
            let sorted: std::collections::BTreeMap<_, _> = e.as_object().unwrap().iter().collect();
            let t = serde_json::to_string(&sorted).unwrap();
            prev = ac::hash_line(&t);
            out.push(t);
        }
        let proof = json!({
            "pin": {"log": "crew", "seq": 5, "hash": ac::hash_line(&out[0])},
            "lines": out,
            "head": {"seq": 5 + out.len() as u64 - 1, "hash": prev},
        });
        super::contract::check("crew_audit_proof.json", &proof);
    }
    // Accepting is an owner command that leaves a durable line saying who, which pin and which head.
    let crew_head = batched["heads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["log"] == "crew")
        .unwrap()
        .clone();
    // A head that is not a line of the log is refused; so is a key the server does not sign with.
    for bad in [
        json!({"log": "crew", "seq": 1, "hash": "a".repeat(64), "new_seq": 9, "new_hash": "b".repeat(64)}),
        json!({"key_id": "SHA256:not-ours"}),
    ] {
        assert!(client.call("crew_audit_accept", bad).await.is_err());
    }
    client
        .call(
            "crew_audit_accept",
            json!({"log": "crew", "seq": 1, "hash": "a".repeat(64),
                   "new_seq": crew_head["seq"], "new_hash": crew_head["hash"]}),
        )
        .await
        .unwrap();
    client
        .call("crew_audit_accept", json!({"key_id": crew_head["key_id"]}))
        .await
        .unwrap();
    let key_line = client
        .call("crew_audit", json!({"kind": "audit_key_accepted"}))
        .await
        .unwrap();
    assert_eq!(key_line["entries"][0]["key_id"], crew_head["key_id"]);
    let accepted = client
        .call("crew_audit", json!({"kind": "audit_history_accepted"}))
        .await
        .unwrap();
    let line = &accepted["entries"][0];
    assert_eq!(
        (
            line["log"].as_str(),
            line["pinned_seq"].as_u64(),
            line["new_head"]["seq"].as_u64()
        ),
        (Some("crew"), Some(1), crew_head["seq"].as_u64())
    );
    assert_eq!(
        line["actor"]["kind"]
            .as_str()
            .or(line["by"]["kind"].as_str()),
        Some("person")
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
    super::contract::check("crew_audit_chain.json", &fixture);

    // An agent's own connection reads, verifies and discloses nothing about the record of itself.
    let own = HostClient::connect_dir(&dir, &format!("crewmate:{id}"))
        .await
        .unwrap();
    for (cmd, args) in [
        ("crew_audit_verify", json!({})),
        ("crew_audit_head", json!({})),
        ("crew_audit_key", json!({})),
        (
            "crew_audit_accept",
            json!({"log": "crew", "seq": 1, "hash": "a".repeat(64), "new_seq": 2, "new_hash": "b".repeat(64)}),
        ),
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

#[test]
fn accepting_a_history_needs_act_on_the_phone() {
    let c = HostCmd::crew_inner(
        "crew_audit_accept",
        &json!({"log": "crew", "seq": 1, "hash": "a", "new_seq": 2, "new_hash": "b"}),
    )
    .unwrap();
    assert_eq!(required_scope(&c), Ok(Scope::Act));
}

// #1054 security review: a person confirms a whole list in one action, and the limiter of accepts a minute (a script,
// not a person) must not refuse most of it. One call takes the list, records each line on its own and names the ones
// it refused; the call counts once.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_of_contradicted_lines_is_accepted_in_one_call_and_a_bad_one_does_not_stop_the_rest()
{
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Lies").await;
    client
        .call(
            "crewmate_secret_set",
            json!({"id": id, "key": "A_KEY", "value": "x-secret-value"}),
        )
        .await
        .unwrap();
    let log = format!("crewmate:{id}");
    let head = client
        .call("crew_audit_head", json!({"logs": ["crew", log]}))
        .await
        .unwrap();
    let pin = head["heads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["log"] == log.as_str())
        .unwrap()
        .clone();
    // Lines someone planted in the crew log, past the limit of accepts a minute.
    let crew = dir.join("crew-audit.jsonl");
    let text = std::fs::read_to_string(&crew).unwrap();
    let last = serde_json::from_str::<Value>(text.lines().last().unwrap()).unwrap()["seq"]
        .as_u64()
        .unwrap();
    let planted: Vec<String> = (1..=15)
        .map(|i| {
            json!({"kind": "crewmate_deleted", "id": id, "seq": last + i,
                   "audit_head": {"seq": 1, "hash": "f".repeat(64)}})
            .to_string()
        })
        .collect();
    let mut all = text.clone();
    all.push_str(&format!("{}\n", planted.join("\n")));
    std::fs::write(&crew, all).unwrap();
    let mut lines: Vec<Value> = planted
        .iter()
        .enumerate()
        .map(|(i, l)| {
            json!({"log": log, "seq": pin["seq"], "hash": pin["hash"],
                   "line_seq": last + 1 + i as u64, "line_hash": ac::hash_line(l)})
        })
        .collect();
    // One that names a line the crew log does not carry.
    lines[3]["line_hash"] = json!("b".repeat(64));
    let reply = client
        .call(
            "crew_audit_accept",
            json!({"reason": "contradicted", "lines": lines}),
        )
        .await
        .unwrap();
    let refused = reply["refused"].as_array().unwrap();
    assert_eq!(refused.len(), 1, "{reply}");
    assert_eq!(refused[0]["index"], 3);
    let recorded = std::fs::read_to_string(&crew)
        .unwrap()
        .lines()
        .filter(|l| l.contains("audit_history_accepted"))
        .count();
    assert_eq!(recorded, 14);
    // No list, or more than a person confirms in one go, is not a request.
    for bad in [json!([]), json!(vec![lines[0].clone(); 101])] {
        assert!(
            client
                .call(
                    "crew_audit_accept",
                    json!({"reason": "contradicted", "lines": bad})
                )
                .await
                .is_err()
        );
    }
    client.call("shutdown", json!({})).await.ok();
}
