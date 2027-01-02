//! Real payloads for the apps, written by the host that says them.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::tests_one_agent::{APPROVAL, Host, OMP_APPROVAL, phone_ok};
use crate::mobile::tests::Phone;

/// Every path of `v` with the type found there.
fn shape(v: &Value, at: &str, out: &mut std::collections::BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                shape(v, &format!("{at}.{k}"), out);
            }
        }
        Value::Array(a) => a.iter().for_each(|v| shape(v, &format!("{at}[]"), out)),
        Value::Null => {}
        Value::Bool(_) => drop(out.insert(format!("{at}:bool"))),
        Value::Number(_) => drop(out.insert(format!("{at}:number"))),
        Value::String(_) => drop(out.insert(format!("{at}:string"))),
    }
}

/// Real payloads for the phone and the desktop: `UPDATE_FIXTURES=1` writes them again; else every field they hold must
/// still be said.
fn fixture(names: &[&str], real: &Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in names {
        let path = root.join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, serde_json::to_string_pretty(real).unwrap() + "\n").unwrap();
            continue;
        }
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let (mut was, mut is) = Default::default();
        shape(&kept, "", &mut was);
        shape(real, "", &mut is);
        let gone: Vec<_> = was.difference(&is).collect();
        assert!(
            gone.is_empty(),
            "{name}: no longer said, run with UPDATE_FIXTURES=1: {gone:#?}"
        );
    }
}

/// One refusal of each kind, as the phone gets it.
async fn refusals(phone: &mut Phone, parent: &str) -> Vec<Value> {
    let mut refusals = Vec::new();
    for (cmd, args) in [
        ("chat_release", json!({"conversation": parent})),
        ("chat_since", json!({"conversation": "0000"})),
        ("chat_open", json!({"agent": "claude", "project": "none"})),
        (
            "chat_file_put",
            json!({"conversation": parent, "upload": "f2", "seq": 3, "data": "", "name": "a"}),
        ),
    ] {
        let r = phone.call(cmd, args).await.unwrap();
        assert_eq!(r["ok"], false, "{cmd}: {r}");
        refusals.push(json!({"cmd": cmd, "reply": r}));
    }
    refusals
}

#[tokio::test(flavor = "multi_thread")]
async fn the_payloads_of_one_agent_are_the_ones_the_apps_read() {
    let h = Host::new().await;
    h.script("omp", OMP_APPROVAL);
    h.script("claude", APPROVAL);
    let parent = h.open("claude").await;
    let mut phone = h.phone(&["read", "act", "approve"]).await;
    // A second phone only listens: a call skips the pushes that come before its reply.
    let mut listener = h.phone(&["read", "act", "approve"]).await;
    phone_ok(&mut listener, "push_wants", json!({"caps": ["chat_run"]})).await;
    let png = STANDARD.encode(include_bytes!("testdata/dot.png"));
    let picture = phone_ok(
        &mut phone,
        "chat_picture_put",
        json!({"conversation": parent, "upload": "p1", "seq": 0, "last": true, "data": png}),
    )
    .await;
    let file = phone_ok(
        &mut phone,
        "chat_file_put",
        json!({"conversation": parent, "upload": "f1", "seq": 0, "last": true, "name": "notes of today.txt",
            "data": STANDARD.encode("notes")}),
    )
    .await;
    phone_ok(
        &mut phone,
        "chat_profile",
        json!({"conversation": parent, "name": "Marina", "instructions": "Be brief.",
            "look": {"color": "blue", "eyes": "round", "hat": "none"}}),
    )
    .await;
    let text = format!("go\n@\"{}\"", file["path"].as_str().unwrap());
    phone_ok(
        &mut phone,
        "chat_send",
        json!({"conversation": parent, "client_id": "m1", "text": text,
            "images": [{"mime": "image/png", "data": "", "hash": picture["hash"]}]}),
    )
    .await;
    let card = h.card(&parent).await;
    // The mail would add the helper's notice to the running turn whenever its tick fell before the answer below, and
    // the fake claude never says it read one: the turn then never ends.
    h.ok("mail_quiet", json!({"on": true})).await;
    h.delegate(&parent, "omp", "d1").await;
    h.helper_until(&parent, "waiting").await;
    h.send(&parent, "m2", "and then?").await;
    let open = phone_ok(
        &mut phone,
        "chat_open",
        json!({"conversation": parent, "peek": true}),
    )
    .await;
    let overview = phone_ok(&mut phone, "agents_overview", json!({"chats": true})).await;
    h.ok(
        "chat_answer",
        json!({"conversation": parent, "ask": card, "answer": {"allow": true}}),
    )
    .await;
    h.done(&parent).await;

    h.script("claude", include_str!("testdata/claude-question.jsonl"));
    let asking = h.open("claude").await;
    h.send(&asking, "q1", "go").await;
    h.card(&asking).await;
    let mut since = phone_ok(&mut phone, "chat_since", json!({"conversation": parent})).await;
    let question = phone_ok(&mut phone, "chat_since", json!({"conversation": asking})).await;
    since["events"]
        .as_array_mut()
        .unwrap()
        .extend(question["events"].as_array().unwrap().iter().cloned());
    let pushes = listener.pushes(500).await;
    let mut seen = std::collections::BTreeSet::new();
    let pushes: Vec<Value> = pushes
        .into_iter()
        .filter(|p| seen.insert(format!("{} {}", p["ev"], p["event"]["type"])))
        .collect();
    let refusals = refusals(&mut phone, &parent).await;

    let phone_dir = "apps/mobile/test/fixtures";
    let desktop_dir = "apps/desktop/src/lib/__fixtures__";
    let both = |name: &str| {
        [
            format!("{phone_dir}/{}.json", name.replace('-', "_")),
            format!("{desktop_dir}/{name}.json"),
        ]
    };
    for (name, real) in [
        ("agents-overview-chats", &overview),
        ("chat-open", &open),
        ("chat-since", &since),
        ("chat-pushes", &json!(pushes)),
        ("chat-file-put", &file),
        ("chat-refusals", &json!(refusals)),
    ] {
        let [a, b] = both(name);
        fixture(&[&a, &b], real);
    }
}
