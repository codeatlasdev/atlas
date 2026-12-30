//! Invites (#1313) through a real hostd and the desktop's own dialer: a second computer joins over iroh with a link and no
//! SSH, the invite is single use and ends in a way the join sheet can tell, five wrong tokens lock it, the token is never
//! stored, only the owner makes invites, and what a role may do is what the member's device is held to.

use std::time::Duration;

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::dial::{DialKind, Dialer, InviteLink, Joining};
use super::tests::{daemon, pair_start};
use crate::HostClient;
use crate::crew::tests::fixture::hub_of;

fn code_of(e: &anyhow::Error) -> &'static str {
    e.downcast_ref::<Coded>().map_or("", |c| c.code)
}

async fn invite(owner: &HostClient, args: Value) -> Value {
    let mut v = owner.call("invite_create", args).await.unwrap();
    // The gateway has bound, but its addresses can lag a moment: renew (same invite) until the link carries one.
    for _ in 0..1200 {
        if v["app_link"].as_str().is_some_and(|l| l.contains("addr=")) {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let id = v["invite"]["id"].as_str().unwrap().to_string();
        v = owner.call("invite_renew", json!({"id": id})).await.unwrap();
    }
    panic!("the gateway published no address");
}

fn joining(name: &str) -> Joining<'_> {
    Joining {
        name,
        github: None,
        device: "Atlas Desktop on luan-mac",
    }
}

fn dialer() -> Dialer {
    Dialer::new(iroh::SecretKey::generate()).offline()
}

/// A second computer, no SSH: preview, join, appear in People with the invited role, and be held to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_desktop_joins_over_iroh_with_a_link_and_is_held_to_its_role() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    let made = invite(
        &owner,
        json!({"role": "operator", "name": "Luan", "note": "Start with the api crewmate", "expires_in_s": 3600}),
    )
    .await;
    assert!(
        made["link"]
            .as_str()
            .unwrap()
            .starts_with("https://atlas.codeatlas.com.br/join#"),
        "{made}"
    );
    let code = made["code"].as_str().unwrap();
    assert_eq!(code.len(), 19, "{code}");

    // The link opens the join page's way too (fragment) and the typed code works with the server id.
    let web = InviteLink::parse(made["link"].as_str().unwrap()).unwrap();
    let app = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    assert_eq!(web, app);
    let typed = InviteLink::from_code(&app.target.node, &code.to_lowercase()).unwrap();
    assert_eq!(typed.token, app.token);

    let luan = dialer();
    let preview = luan.invite_preview(&app).await.unwrap();
    assert_eq!(preview["role"], "operator");
    assert_eq!(preview["name"], "Luan");
    assert_eq!(preview["note"], "Start with the api crewmate");
    assert!(
        preview["can"].as_array().unwrap().contains(&json!("task")),
        "{preview}"
    );
    assert!(
        preview["cannot"]
            .as_array()
            .unwrap()
            .contains(&json!("secrets")),
        "{preview}"
    );
    // A preview pairs nothing and spends nothing.
    assert_eq!(
        owner.call("mobile_devices", json!({})).await.unwrap()["devices"],
        json!([])
    );

    let (link, joined) = luan.invite_redeem(&app, &joining("Luan")).await.unwrap();
    let member = joined["member"]["id"].as_str().unwrap().to_string();
    assert_eq!(joined["member"]["role"], "operator");
    assert_eq!(joined["note"], "Start with the api crewmate");

    // People: the member is there with the invited role, who invited them and their device.
    let list = owner.call("member_list", json!({})).await.unwrap();
    let m = list["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == member.as_str())
        .unwrap();
    assert_eq!(
        (m["name"].as_str(), m["role"].as_str()),
        (Some("Luan"), Some("operator"))
    );
    assert_eq!(m["invited_by"], "owner");
    assert_eq!(m["devices"][0]["name"], "Atlas Desktop on luan-mac");

    // The device is theirs with the role's ceiling: no terminal, and the owner's commands are refused by the role.
    assert_eq!(
        super::dial::scopes_of(link.device.as_ref().unwrap()),
        ["read", "act", "approve"]
    );
    link.client.call("crewmate_list", json!({})).await.unwrap();
    for cmd in ["invite_create", "invite_list"] {
        let e = link
            .client
            .call(cmd, json!({"role": "viewer"}))
            .await
            .unwrap_err();
        assert_eq!(code_of(&e), "crew.member.forbidden", "{cmd}: {e}");
    }

    // The audit says it was made, redeemed, and who joined, under the new member's id.
    for kind in ["invite_created", "invite_redeemed", "member_joined"] {
        let a = owner
            .call("crew_audit", json!({"kind": kind, "limit": 5}))
            .await
            .unwrap();
        assert_eq!(a["entries"].as_array().unwrap().len(), 1, "{kind}: {a}");
    }
    let joined_line = owner
        .call("crew_audit", json!({"kind": "member_joined", "limit": 1}))
        .await
        .unwrap();
    let e = &joined_line["entries"][0];
    assert_eq!(e["member"], member.as_str());
    assert_eq!(e["role"], "operator");
    assert_eq!(e["invited_by"], "owner");
    assert!(e["device"].as_str().unwrap().starts_with("phone:"), "{e}");
    owner.call("shutdown", json!({})).await.ok();
}

/// An invite to one project: before joining and after, the person is told of it and of no other.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_invited_to_a_project_joins_that_one_and_hears_of_no_other() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    for (group, mate) in [("AC", "Alfa"), ("Cofre Azul", "Sentinela")] {
        let args = json!({"name": group, "projects": []});
        let g = owner.call("group_create", args).await.unwrap();
        let args = json!({"name": mate, "role": "r", "agent": "claude", "approval": "ask"});
        let c = owner.call("crewmate_create", args).await.unwrap();
        let args = json!({"id": c["id"], "group": g["id"]});
        owner.call("crewmate_set_group", args).await.unwrap();
    }
    let to_ac = json!({"name": "Rica", "projects": [{"group": "ac", "role": "viewer"}]});
    let made = invite(&owner, to_ac).await;
    assert_eq!(made["invite"]["projects"][0]["name"], "AC", "{made}");
    let link = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    let rica = dialer();
    let preview = rica.invite_preview(&link).await.unwrap();
    assert_eq!(preview["projects"][0]["name"], "AC", "{preview}");
    let (joined, reply) = rica.invite_redeem(&link, &joining("Rica")).await.unwrap();
    assert_eq!(reply["member"]["projects"][0]["role"], "viewer", "{reply}");
    let mut told = format!("{preview}{reply}");
    for cmd in ["crewmate_list", "group_list", "member_list", "info"] {
        let v = joined.client.call(cmd, json!({})).await.unwrap();
        told.push_str(&v.to_string());
    }
    assert!(told.contains("Alfa"), "{told}");
    assert!(
        !told.contains("Cofre") && !told.contains("Sentinela"),
        "{told}"
    );

    // The project is gone before the invite is used: there is nothing to join, least of all the server.
    let args = json!({"name": "Breve", "projects": []});
    let brief = owner.call("group_create", args).await.unwrap();
    let args = json!({"projects": [{"group": "Breve", "role": "operator"}]});
    let made = invite(&owner, args).await;
    let link = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    let args = json!({"id": brief["id"]});
    owner.call("group_delete", args).await.unwrap();
    let e = dialer().invite_redeem(&link, &joining("X")).await.err();
    assert_eq!(e.unwrap().kind, DialKind::InviteRevoked);
    let list = owner.call("member_list", json!({})).await.unwrap();
    assert_eq!(list["members"].as_array().unwrap().len(), 2, "{list}");
    owner.call("shutdown", json!({})).await.ok();
}

/// Single use, and each way an invite ends is told apart (with the owner's name to ask).
#[tokio::test(flavor = "multi_thread")]
async fn an_invite_is_used_once_and_each_ending_is_told_apart() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    owner
        .call("member_set", json!({"id": "owner", "name": "Matheus"}))
        .await
        .unwrap();
    let hub = hub_of(tmp.path()).await;

    // Used.
    let made = invite(&owner, json!({"role": "viewer"})).await;
    let link = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    dialer()
        .invite_redeem(&link, &joining("Ana"))
        .await
        .unwrap();
    let e = dialer()
        .invite_redeem(&link, &joining("Bia"))
        .await
        .err()
        .unwrap();
    assert_eq!(e.kind, DialKind::InviteUsed, "{e}");
    assert_eq!(e.args["owner"], "Matheus");
    let e = dialer().invite_preview(&link).await.err().unwrap();
    assert_eq!(e.kind, DialKind::InviteUsed, "{e}");
    assert_eq!(
        owner.call("member_list", json!({})).await.unwrap()["members"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "the second try joined nobody"
    );

    // Expired: refused with that reason, nothing joins; and the audit says so once.
    let made = invite(&owner, json!({"role": "operator"})).await;
    let id = made["invite"]["id"].as_str().unwrap().to_string();
    let link = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    hub.crew.members.invites.expire_now(&id);
    let e = dialer()
        .invite_redeem(&link, &joining("Cy"))
        .await
        .err()
        .unwrap();
    assert_eq!(e.kind, DialKind::InviteExpired, "{e}");
    owner.call("invite_list", json!({})).await.unwrap();
    owner.call("invite_list", json!({})).await.unwrap();
    let a = owner
        .call("crew_audit", json!({"kind": "invite_expired", "limit": 5}))
        .await
        .unwrap();
    assert_eq!(a["entries"].as_array().unwrap().len(), 1, "{a}");

    // Revoked while the sheet is open: the join fails with that reason.
    let made = invite(&owner, json!({"role": "viewer"})).await;
    let id = made["invite"]["id"].as_str().unwrap().to_string();
    let link = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    dialer().invite_preview(&link).await.unwrap();
    owner
        .call("invite_revoke", json!({"id": id}))
        .await
        .unwrap();
    let e = dialer()
        .invite_redeem(&link, &joining("Di"))
        .await
        .err()
        .unwrap();
    assert_eq!(e.kind, DialKind::InviteRevoked, "{e}");
    let a = owner
        .call("crew_audit", json!({"kind": "invite_revoked", "limit": 5}))
        .await
        .unwrap();
    assert_eq!(a["entries"].as_array().unwrap().len(), 1, "{a}");
    // An ended invite cannot be revoked or renewed again: the owner makes another.
    for cmd in ["invite_revoke", "invite_renew"] {
        let e = owner.call(cmd, json!({"id": id})).await.unwrap_err();
        assert_eq!(code_of(&e), "crew.invite.not_pending", "{cmd}: {e}");
    }
    owner.call("shutdown", json!({})).await.ok();
}

/// Five wrong tokens for one invite lock it, even for the right token; a token that names nothing is just wrong.
#[tokio::test(flavor = "multi_thread")]
async fn five_wrong_tokens_lock_the_invite_and_the_owner_still_sees_and_revokes_it() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    let made = invite(&owner, json!({"role": "operator"})).await;
    let id = made["invite"]["id"].as_str().unwrap().to_string();
    let right = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();

    // The tag is the invite's; the secret is wrong.
    let mut wrong = right.clone();
    wrong.token = format!("{}{}", &right.token[..4], "0000000000AB");
    assert_ne!(wrong.token, right.token);
    for n in 1..=5 {
        let e = dialer()
            .invite_redeem(&wrong, &joining("X"))
            .await
            .err()
            .unwrap();
        assert_eq!(e.kind, DialKind::InviteInvalid, "try {n}: {e}");
    }
    let e = dialer()
        .invite_redeem(&right, &joining("Luan"))
        .await
        .err()
        .unwrap();
    assert_eq!(e.kind, DialKind::InviteLocked, "{e}");

    let list = owner.call("invite_list", json!({})).await.unwrap();
    assert_eq!(list["invites"][0]["state"], "locked", "{list}");
    let a = owner
        .call("crew_audit", json!({"kind": "invite_locked", "limit": 5}))
        .await
        .unwrap();
    assert_eq!(a["entries"].as_array().unwrap().len(), 1, "{a}");
    owner
        .call("invite_revoke", json!({"id": id}))
        .await
        .unwrap();

    // A token for no invite is answered like a wrong one: nothing to learn from it.
    let mut nobody = right.clone();
    nobody.token = "ZZZZZZZZZZZZZZZZ".into();
    let e = dialer().invite_preview(&nobody).await.err().unwrap();
    assert_eq!(e.kind, DialKind::InviteInvalid, "{e}");
    owner.call("shutdown", json!({})).await.ok();
}

/// What is on disk is a hash: the token, and the secret half of it, are in no file; the pairing code is not an invite and
/// an invite is not a pairing code.
#[tokio::test(flavor = "multi_thread")]
async fn the_token_is_never_stored_and_is_never_a_pairing_code() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    let made = invite(&owner, json!({"role": "viewer", "name": "Ana"})).await;
    let token = made["token"].as_str().unwrap();
    let file = std::fs::read_to_string(tmp.path().join("members/invites.json")).unwrap();
    assert!(!file.contains(token), "{file}");
    assert!(!file.contains(&token[4..]), "{file}");
    assert!(file.contains("\"hash\""), "{file}");
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(tmp.path().join("members/invites.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let list = owner.call("invite_list", json!({})).await.unwrap();
    let flat = list.to_string();
    assert!(!flat.contains(token) && !flat.contains("hash"), "{flat}");

    // The invite does not pair as a code (`pair` takes six digits) ...
    let start = pair_start(&owner).await;
    let link = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    let mut as_code = super::dial::PairLink::from_code(&link.target.node, "123456").unwrap();
    as_code.code = token.chars().take(6).collect();
    assert!(dialer().pair(&as_code, "x").await.is_err());
    // ... and the code of a pairing does not redeem an invite.
    let mut guess = link.clone();
    guess.token = format!("{}{}", &link.token[..4], start["code"].as_str().unwrap());
    assert!(dialer().invite_redeem(&guess, &joining("x")).await.is_err());
    // Neither paired anyone.
    assert_eq!(
        owner.call("mobile_devices", json!({})).await.unwrap()["devices"],
        json!([])
    );
    owner.call("shutdown", json!({})).await.ok();
}

/// Only for a role that exists, for at most 7 days; the owner can renew a link and the old one stops working.
#[tokio::test(flavor = "multi_thread")]
async fn an_invite_is_for_operator_or_viewer_and_a_renewed_link_replaces_the_old() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    for args in [
        json!({"role": "owner"}),
        json!({"role": "admin"}),
        json!({"role": "viewer", "expires_in_s": 8 * 24 * 3600}),
        json!({"role": "viewer", "expires_in_s": 5}),
        json!({"role": "viewer", "name": "a\nb"}),
    ] {
        let e = owner.call("invite_create", args.clone()).await.unwrap_err();
        assert_eq!(code_of(&e), "hostd.invalid_argument", "{args}: {e}");
    }
    let made = invite(&owner, json!({"role": "viewer"})).await;
    let id = made["invite"]["id"].as_str().unwrap().to_string();
    let first = made["invite"]["expires_at"].as_u64().unwrap();
    let old = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    let renewed = owner.call("invite_renew", json!({"id": id})).await.unwrap();
    assert_eq!(renewed["invite"]["id"], id.as_str());
    assert_eq!(renewed["invite"]["expires_at"], first, "same expiry");
    assert_ne!(renewed["token"], made["token"]);
    let e = dialer().invite_preview(&old).await.err().unwrap();
    assert_eq!(e.kind, DialKind::InviteInvalid, "{e}");
    let new = InviteLink::parse(renewed["app_link"].as_str().unwrap()).unwrap();
    dialer().invite_preview(&new).await.unwrap();
    owner.call("shutdown", json!({})).await.ok();
}

/// A GitHub login that cannot be resolved refuses the join and spends nothing: the person fixes it or leaves it empty.
#[tokio::test(flavor = "multi_thread")]
async fn a_github_login_that_cannot_be_checked_does_not_spend_the_invite() {
    use crate::crew::github::app::http::TEST_API_BASE;
    let tmp = tempfile::tempdir().unwrap();
    let owner = daemon(tmp.path()).await;
    let made = invite(&owner, json!({"role": "operator"})).await;
    let link = InviteLink::parse(made["app_link"].as_str().unwrap()).unwrap();
    // Nothing listens there: "cannot reach GitHub".
    *TEST_API_BASE.lock() = Some("http://127.0.0.1:9".into());
    let e = dialer()
        .invite_redeem(
            &link,
            &Joining {
                github: Some("luan-dev"),
                ..joining("Luan")
            },
        )
        .await
        .err()
        .unwrap();
    *TEST_API_BASE.lock() = None;
    assert_eq!(e.kind, DialKind::InviteGithub, "{e}");
    assert_eq!(e.args["why"], "unreachable");
    // A login GitHub could never have given is refused before GitHub is asked.
    let e = dialer()
        .invite_redeem(
            &link,
            &Joining {
                github: Some("-bad-"),
                ..joining("Luan")
            },
        )
        .await
        .err()
        .unwrap();
    assert_eq!(e.kind, DialKind::Other, "{e}");
    // Still good: it joins without the account.
    dialer()
        .invite_redeem(&link, &joining("Luan"))
        .await
        .unwrap();
    owner.call("shutdown", json!({})).await.ok();
}
