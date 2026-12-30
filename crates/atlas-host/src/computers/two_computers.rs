//! Two real hostds in two directories of this machine, joined over iroh on loopback: the pairing with its yes, a
//! terminal on the other one, a lost connection, a revoke, and who may not do any of it.

use std::path::Path;
use std::time::Duration;

use atlas_core::scaling::HANG;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt};

use crate::HostClient;
use crate::client::{attach_raw_computer, computer};
use crate::crew::tests::fixture::hub_of;
use crate::mobile::short_code::Rendezvous;
use crate::mobile::tests::{Phone, computer_daemon, daemon, pair_start};
use crate::mobile::{ALL_SCOPES, OWN, required_scope};
use crate::protocol::HostCmd;

/// The person at a computer: their app, never an agent, whatever runs this test.
async fn person(dir: &Path) -> HostClient {
    let c = HostClient::connect_dir(dir, "desktop").await.unwrap();
    c.call("info", json!({})).await.unwrap();
    c
}

async fn two() -> (tempfile::TempDir, HostClient, tempfile::TempDir, HostClient) {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let _ = computer_daemon(a.path()).await;
    let _ = computer_daemon(b.path()).await;
    let (pa, pb) = (person(a.path()).await, person(b.path()).await);
    (a, pa, b, pb)
}

fn code_of(e: &anyhow::Error) -> &str {
    e.downcast_ref::<atlas_core::progress::Coded>()
        .map_or("", |c| c.code)
}

/// Short codes of these daemons are looked up in `store`, never in the public relay.
async fn look_up_in(store: &Path, dirs: &[&Path]) {
    for dir in dirs {
        let hub = hub_of(dir).await;
        *hub.mobile.codes.rendezvous.write() = Rendezvous::Dir(store.to_path_buf());
    }
}

/// B shares, A pastes, the person at B answers. What A's `computer_add` returned.
async fn join(a: &Path, b: &HostClient, allow: bool) -> anyhow::Result<Value> {
    let share = b.call("computer_share", json!({})).await?;
    let code = share["code"].as_str().unwrap().to_string();
    assert!(code.starts_with("atlas-computer://"), "{code}");
    add(a, b, code, allow).await
}

/// A adds `target`, and the person at B answers.
async fn add(a: &Path, b: &HostClient, target: String, allow: bool) -> anyhow::Result<Value> {
    let mut pushes = b.events();
    let adding = {
        let a = person(a).await;
        tokio::spawn(async move { a.call("computer_add", json!({"target": target})).await })
    };
    let request = tokio::time::timeout(HANG, async {
        loop {
            let ev = pushes.recv().await.unwrap();
            if ev["ev"] == "computer_request" {
                return ev["request"].as_str().unwrap().to_string();
            }
        }
    })
    .await
    .expect("the other computer is asked");
    b.call(
        "computer_confirm",
        json!({"request": request, "allow": allow}),
    )
    .await?;
    adding.await.unwrap()
}

/// Read `raw` until it has shown `text`.
async fn until(raw: &mut crate::client::RawPty, text: &str) {
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    tokio::time::timeout(HANG, async {
        while !String::from_utf8_lossy(&seen).contains(text) {
            let n = raw.reader.read(&mut buf).await.unwrap();
            assert!(n > 0, "the terminal closed before {text:?}");
            seen.extend_from_slice(&buf[..n]);
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{text:?} never arrived"));
}

async fn shell(c: &HostClient, dir: &Path, script: &str) -> String {
    let v = c
        .call(
            "pty_create",
            json!({"cwd": dir.to_string_lossy(), "argv": ["sh", "-c", script]}),
        )
        .await
        .unwrap();
    v["pty"].as_str().unwrap().to_string()
}

async fn type_line(c: &HostClient, pty: &str, line: &str) {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.encode(format!("{line}\n"));
    c.call("pty_write", json!({"pty": pty, "data": data}))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_computer_joins_with_a_yes_runs_a_terminal_survives_a_lost_link_and_is_cut_by_revoke() {
    let (a, pa, b, pb) = two().await;
    let added = join(a.path(), &pb, true).await.unwrap();
    let id = added["id"].as_str().unwrap().to_string();
    assert_eq!(added["link"], "live", "{added}");
    assert_eq!(added["os"], std::env::consts::OS);
    let access = pb.call("computer_list", json!({})).await.unwrap()["access"].clone();
    assert_eq!(access.as_array().unwrap().len(), 1, "{access}");
    let a_id = access[0]["id"].as_str().unwrap().to_string();

    // Named by the other computer's own name, over a stream of the local hostd.
    let name = added["name"].as_str().unwrap().to_string();
    let far = computer(a.path(), "desktop", &name).await.unwrap();
    let theirs = far.call("info", json!({})).await.unwrap();
    assert_eq!(theirs["computer"]["id"], id.as_str());

    let talk = shell(&far, b.path(), "while read l; do echo got-$l; done").await;
    let loud = shell(
        &far,
        b.path(),
        "read go; yes 0123456789012345678901234567890123456789",
    )
    .await;
    // A terminal that prints without end and that nobody reads holds its own stream only.
    let _unread = attach_raw_computer(a.path(), &id, &loud, false)
        .await
        .unwrap();
    let mut raw = attach_raw_computer(a.path(), &id, &talk, true)
        .await
        .unwrap();
    type_line(&far, &loud, "go").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    for n in 0..5 {
        type_line(&far, &talk, &format!("n{n}")).await;
        until(&mut raw, &format!("got-n{n}")).await;
    }

    // The other computer's gateway goes and comes back: the terminal is still there.
    let hub = hub_of(b.path()).await;
    assert!(hub.mobile.close().await);
    tokio::time::timeout(HANG, async {
        let mut line = Vec::new();
        while raw.reader.read_until(b'\n', &mut line).await.unwrap_or(0) > 0 {}
    })
    .await
    .expect("the stream ends with the link");
    hub.mobile.ensure_endpoint().await.unwrap();
    let far = computer(a.path(), "desktop", &id).await.unwrap();
    let text = far.call("pty_read", json!({"pty": talk})).await.unwrap();
    assert!(text["text"].as_str().unwrap().contains("got-n4"), "{text}");
    let mut raw = attach_raw_computer(a.path(), &id, &talk, false)
        .await
        .unwrap();

    // Revoked: the open stream ends at once and nothing opens again, here or by falling back.
    pb.call("computer_revoke", json!({"computer": a_id}))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut rest = Vec::new();
        let _ = raw.reader.read_to_end(&mut rest).await;
    })
    .await
    .expect("revoke cuts the live stream");
    let e = computer(a.path(), "desktop", &id).await.err().unwrap();
    assert_eq!(code_of(&e), super::REMOVED, "{e:#}");
    let rows = pa.call("computer_list", json!({})).await.unwrap();
    assert_eq!(rows["computers"][1]["why"], "removed", "{rows}");
    for c in [&pa, &pb] {
        let _ = c.call("pty_kill", json!({"pty": talk})).await;
        let _ = c.call("pty_kill", json!({"pty": loud})).await;
        let _ = c.call("shutdown", json!({})).await;
    }
}

#[tokio::test]
async fn an_unknown_computer_is_an_error_and_a_no_lets_nobody_in() {
    let (a, pa, _b, pb) = two().await;
    let e = computer(a.path(), "desktop", "linux").await.err().unwrap();
    assert_eq!(code_of(&e), super::UNKNOWN, "{e:#}");
    let e = join(a.path(), &pb, false).await.err().unwrap();
    assert_eq!(code_of(&e), super::NOT_CONFIRMED, "{e:#}");
    let rows = pb.call("computer_list", json!({})).await.unwrap();
    assert!(rows["access"].as_array().unwrap().is_empty(), "{rows}");
    let rows = pa.call("computer_list", json!({})).await.unwrap();
    assert_eq!(rows["computers"].as_array().unwrap().len(), 1, "{rows}");
}

#[tokio::test]
async fn an_agent_and_another_computer_cannot_share_confirm_or_add() {
    let (a, _pa, b, pb) = two().await;
    let agent = HostClient::connect_dir(b.path(), "agent:cli")
        .await
        .unwrap();
    for (cmd, args) in [
        ("computer_share", json!({})),
        ("computer_confirm", json!({"request": "x", "allow": true})),
        ("computer_add", json!({"target": "me@box"})),
        ("computer_allow", json!({"node": "00", "name": "x"})),
        ("computer_revoke", json!({"computer": "x"})),
    ] {
        let e = agent.call(cmd, args).await.unwrap_err();
        assert_eq!(code_of(&e), super::NEEDS_PERSON, "{cmd}: {e:#}");
    }

    join(a.path(), &pb, true).await.unwrap();
    let id = person(a.path())
        .await
        .call("computer_list", json!({}))
        .await
        .unwrap()["computers"][1]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // From A, over the tunnel, as a person and as an agent: full access to B, still never its yes.
    for who in ["desktop", "agent:cli"] {
        let far = computer(a.path(), who, &id).await.unwrap();
        far.call("fs_stat", json!({"path": b.path().to_string_lossy()}))
            .await
            .unwrap();
        let e = far.call("computer_share", json!({})).await.unwrap_err();
        assert_eq!(code_of(&e), super::NEEDS_PERSON, "{who}: {e:#}");
    }
    // And no further: B is not a way to a third computer.
    let far = computer(a.path(), "desktop", &id).await.unwrap();
    let e = far
        .call("computer_tunnel", json!({"computer": "x"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), super::NEEDS_PERSON, "{e:#}");
}

/// What a link grants is what the computer that shows it decided: a phone's code never makes a computer, and a
/// computer's code pairs no phone.
#[tokio::test]
async fn a_phone_code_makes_no_computer_and_a_computer_code_pairs_no_phone() {
    let (_a, _pa, b, pb) = two().await;
    let phone_code = pair_start(&pb).await;
    let mut phone = Phone::dial(&phone_code).await;
    let r = phone
        .call(
            "pair",
            json!({"code": phone_code["code"], "name": "p", "kind": OWN}),
        )
        .await
        .unwrap();
    assert_eq!(r["error"], "bad code", "{r}");

    let share = pb.call("computer_share", json!({})).await.unwrap();
    let link = url::Url::parse(share["code"].as_str().unwrap()).unwrap();
    let code = link.query_pairs().find(|(k, _)| k == "code").unwrap().1;
    let start = hub_of(b.path()).await.mobile.reach();
    let mut phone = Phone::dial(&start).await;
    let r = phone
        .call("pair", json!({"code": code, "name": "p"}))
        .await
        .unwrap();
    assert_eq!(r["error"], "bad code", "{r}");
    let hub = hub_of(b.path()).await;
    assert!(hub.mobile.devices().is_empty());
}

/// No command changes what a phone may do, and only the pairing of a computer gives everything.
#[tokio::test]
async fn phone_and_invite_devices_keep_their_scopes_over_every_command() {
    let new = |c: &HostCmd| matches!(c, HostCmd::Computer(_));
    let all = crate::protocol_golden::every_command();
    let mut seen = 0;
    for (name, cmd) in &all {
        if new(cmd) {
            seen += 1;
            assert!(required_scope(cmd).is_err(), "{name} reaches a phone");
        }
    }
    assert_eq!(seen, 12, "a computer command is missing from this test");

    let tmp = tempfile::tempdir().unwrap();
    let _ = computer_daemon(tmp.path()).await;
    let hub = hub_of(tmp.path()).await;
    let m = &hub.mobile;
    // A phone, a crew desktop and an invited member, whatever they call themselves.
    m.enroll("phone", "p", Some(OWN), None, ALL_SCOPES.to_vec())
        .unwrap();
    m.enroll("desk", "d", Some("desktop"), None, vec![])
        .unwrap();
    m.enroll("member", "m", Some(OWN), Some("ana".into()), vec![])
        .unwrap();
    for node in ["phone", "desk", "member"] {
        assert!(!m.is_own(node), "{node}");
    }
    m.enroll_own("mac", "mac").unwrap();
    assert!(m.is_own("mac"));
    // Given scopes or a member, it is a computer no more.
    m.set_scopes("mac", vec![]).unwrap();
    assert!(!m.is_own("mac"));
    m.enroll_own("mac", "mac").unwrap();
    m.assign("mac", Some("ana".into()), vec![]).unwrap();
    assert!(!m.is_own("mac"));
}

#[tokio::test]
async fn eight_characters_find_the_computer_once_and_grant_only_what_they_were_made_for() {
    let (a, _pa, b, pb) = two().await;
    let store = tempfile::tempdir().unwrap();
    look_up_in(store.path(), &[a.path(), b.path()]).await;

    let phone = pair_start(&pb).await;
    let short = phone["short_code"].as_str().unwrap().to_string();
    // A phone's short code is no computer's: nothing is added and nothing is asked.
    let e = person(a.path())
        .await
        .call("computer_add", json!({"target": short}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), super::BAD_LINK, "{e:#}");
    // Whose code it is goes with the refusal: the app and `atlas machine add` say where to use it.
    let refused = e
        .downcast_ref::<atlas_core::progress::Coded>()
        .expect("coded");
    assert_eq!(refused.args["why"], "pair");
    // It pairs a phone, typed however the person types it, and only once.
    let typed = short.replace('-', " ").to_lowercase();
    let mut first = Phone::dial(&phone).await;
    let r = first
        .call("pair", json!({"code": typed, "name": "p"}))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let mut second = Phone::dial(&phone).await;
    let r = second
        .call("pair", json!({"code": short, "name": "q"}))
        .await
        .unwrap();
    assert_eq!(r["ok"], false, "{r}");
    // Who came in is there at once, by name, for the screen's "paired" notice and its Revoke.
    let listed = pb.call("mobile_devices", json!({})).await.unwrap();
    let device = &listed["devices"][0];
    assert_eq!(
        (device["name"].as_str(), device["connected"].as_bool()),
        (Some("p"), Some(true))
    );
    pb.call("mobile_revoke", json!({"node_id": device["node_id"]}))
        .await
        .unwrap();

    let share = pb.call("computer_share", json!({})).await.unwrap();
    let replaced = share["short_code"].as_str().unwrap().to_string();
    let share = pb.call("computer_share", json!({})).await.unwrap();
    let short = share["short_code"].as_str().unwrap().to_string();
    gone(store.path(), &replaced).await;
    add(a.path(), &pb, short.clone(), true).await.unwrap();
    gone(store.path(), &short).await;
    let e = person(a.path())
        .await
        .call("computer_add", json!({"target": short}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), super::CODE_UNKNOWN, "{e:#}");
}

/// The record of `code` stops resolving (it is taken back off the request's path).
async fn gone(store: &Path, code: &str) {
    let store = Rendezvous::Dir(store.to_path_buf());
    let code = crate::mobile::short_code::normalize(code).unwrap();
    tokio::time::timeout(HANG, async {
        while store.find(&code).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the record is taken back");
}

#[tokio::test]
async fn an_invite_has_a_short_code_that_previews_it() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    let store = tempfile::tempdir().unwrap();
    look_up_in(store.path(), &[tmp.path()]).await;
    let invite = owner
        .call("invite_create", json!({"role": "viewer"}))
        .await
        .unwrap();
    let short = invite["short_code"].as_str().unwrap();
    let found = Rendezvous::Dir(store.path().to_path_buf())
        .find(&crate::mobile::short_code::normalize(short).unwrap())
        .await
        .unwrap();
    assert_eq!(found.kind, "invite");
    let reach = hub_of(tmp.path()).await.mobile.reach();
    assert_eq!(found.node, reach["node_id"].as_str().unwrap());
    let mut joiner = Phone::dial(&reach).await;
    let r = joiner
        .call("invite_preview", json!({"invite": short}))
        .await
        .unwrap();
    assert_eq!(r["data"]["role"], "viewer", "{r}");
    let _ = owner.call("shutdown", json!({})).await;
}

/// The same pairing with the public relay in the middle: these two daemons listen on loopback only, with keys of their
/// temp folders, so the record holds nothing of this computer.
#[tokio::test]
#[ignore = "publishes to the public pkarr relay: run by hand, once, when the record changes"]
async fn two_computers_pair_through_the_public_relay() {
    let (a, pa, b, pb) = two().await;
    for dir in [a.path(), b.path()] {
        *hub_of(dir).await.mobile.codes.rendezvous.write() = Rendezvous::Public;
    }
    let share = pb.call("computer_share", json!({})).await.unwrap();
    let short = share["short_code"]
        .as_str()
        .expect("the relay took the record")
        .to_string();
    let added = add(a.path(), &pb, short.clone(), true).await.unwrap();
    // i18n-ignore: a manual test's report
    println!(
        "relay: added {} by its code over the {} route",
        added["name"], added["route"]
    );
    let code = crate::mobile::short_code::normalize(&short).unwrap();
    tokio::time::timeout(HANG, async {
        while Rendezvous::Public.find(&code).await.is_ok() {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
    .await
    .expect("the spent code stops resolving");
    // i18n-ignore: a manual test's report
    println!("relay: the spent code no longer resolves");
    let _ = pa.call("shutdown", json!({})).await;
    let _ = pb.call("shutdown", json!({})).await;
}

// An agent on one computer is an agent on the other: it answers no prompt, lifts no switch and types into nothing
// hostd cannot prove it may.
#[tokio::test]
async fn an_agent_of_another_computer_is_never_the_person() {
    let (a, _pa, b, pb) = two().await;
    let added = join(a.path(), &pb, true).await.unwrap();
    let name = added["name"].as_str().unwrap().to_string();
    let terminal = shell(&pb, b.path(), "while read l; do echo got-$l; done").await;
    pb.call("mail_quiet", json!({"on": true})).await.unwrap();

    let far = computer(a.path(), "agent:cli", &name).await.unwrap();
    for (cmd, args, code) in [
        ("mail_quiet", json!({"on": false}), "mail.refused"),
        (
            "agent_approve",
            json!({"pane": "p", "req": "r", "allow": true}),
            "crew.approval.forbidden",
        ),
        (
            "pty_write",
            json!({"pty": terminal, "data": "eWVzDQ=="}),
            "term.agent_refused",
        ),
        (
            "chat_send",
            json!({"conversation": "c", "client_id": "k", "text": "yes"}),
            "chat.forbidden",
        ),
    ] {
        let e = far.call(cmd, args).await.expect_err(cmd);
        assert_eq!(code_of(&e), code, "{cmd}: {e:#}");
    }
    let quiet = pb.call("mail_quiet", json!({})).await.unwrap();
    assert_eq!(quiet["quiet"], true, "{quiet}");

    // The person there is still the person.
    let person = computer(a.path(), "desktop", &name).await.unwrap();
    type_line(&person, &terminal, "hello").await;
    person
        .call("mail_quiet", json!({"on": false}))
        .await
        .unwrap();
    let _ = pb.call("pty_kill", json!({"pty": terminal})).await;
}

#[tokio::test]
async fn the_question_holds_only_plain_words_and_both_screens_show_the_same_end_of_the_id() {
    let (a, _pa, _b, pb) = two().await;
    let share = pb.call("computer_share", json!({})).await.unwrap();
    let link = share["code"].as_str().unwrap().to_string();
    let asking = person(a.path()).await;
    let (mut asked, mut told) = (pb.events(), asking.events());
    let adding =
        tokio::spawn(async move { asking.call("computer_add", json!({"target": link})).await });
    let next = |events: &mut tokio::sync::broadcast::Receiver<crate::client::HostEvent>,
                want: &'static str| {
        let mut events = events.resubscribe();
        async move {
            loop {
                let ev = events.recv().await.unwrap();
                if ev["ev"] == want && (want != "computer_progress" || ev["step"] == "pair") {
                    return ev;
                }
            }
        }
    };
    let (request, progress) = tokio::time::timeout(HANG, async {
        tokio::join!(
            next(&mut asked, "computer_request"),
            next(&mut told, "computer_progress")
        )
    })
    .await
    .expect("both screens are told");
    let id = hub_of(a.path()).await.mobile.node_id();
    assert_eq!(request["tail"], &id[id.len() - 6..]);
    assert_eq!(progress["tail"], request["tail"]);
    pb.call(
        "computer_confirm",
        json!({"request": request["request"], "allow": false}),
    )
    .await
    .unwrap();
    assert!(adding.await.unwrap().is_err());

    // Somebody who holds a code writes what it likes.
    let share = pb.call("computer_share", json!({})).await.unwrap();
    let url = url::Url::parse(share["code"].as_str().unwrap()).unwrap();
    let code = url
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let mut asked = pb.events();
    let mut stranger = Phone::dial(&hub_of(_b.path()).await.mobile.reach()).await;
    let pairing = tokio::spawn(async move {
        stranger
            .call(
                "pair",
                json!({"code": code, "kind": OWN, "name": "a\u{1b}[2Jb\u{202e}c", "os": "linux\u{1b}[31m"}),
            )
            .await
    });
    let request = tokio::time::timeout(HANG, async {
        loop {
            let ev = asked.recv().await.unwrap();
            if ev["ev"] == "computer_request" {
                return ev;
            }
        }
    })
    .await
    .expect("asked");
    assert_eq!(request["name"], "a[2Jbc");
    assert_eq!(request["os"], "");
    pb.call(
        "computer_confirm",
        json!({"request": request["request"], "allow": false}),
    )
    .await
    .unwrap();
    let _ = pairing.await;
}

#[tokio::test]
async fn a_cancelled_share_takes_its_record_back() {
    let (_a, _pa, b, pb) = two().await;
    let store = tempfile::tempdir().unwrap();
    look_up_in(store.path(), &[b.path()]).await;
    let share = pb.call("computer_share", json!({})).await.unwrap();
    let short = share["short_code"].as_str().unwrap().to_string();
    pb.call("computer_share_cancel", json!({})).await.unwrap();
    gone(store.path(), &short).await;
}
