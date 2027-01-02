//! The desktop's contract for coded failures.

use std::collections::BTreeMap;

use atlas_core::progress::Coded;

use super::*;

/// Contract with the desktop: `testdata/hostd/hostd-reply-errors.json` is the REAL wire shape
/// of every coded failure of a request: each sample is built by the function hostd uses, written as the reply
/// line, read back by the client, and the `{code, args, message}` the desktop receives is what is stored, next to
/// [`REPLY_CODES`], which `apps/desktop/src/lib/hostReplyText.test.ts` renders from the catalog. `UPDATE_FIXTURES=1`
/// regenerates it.
#[tokio::test]
async fn reply_errors_json_contract() {
    use std::io::{Error, ErrorKind as K};
    // The OS's own words, fixed: the fixture is the same on every runner.
    let os = |kind, text: &str| Error::new(kind, text.to_string());
    let cwd = std::env::temp_dir();
    let cwd = cwd.to_str().unwrap();
    let Err(atlas_core::progress::Failure::Coded(empty_argv)) =
        atlas_core::exec::run("/", &[], &BTreeMap::new(), None, 1000).await
    else {
        panic!("an empty argv is a coded failure");
    };
    let samples = [
        crate::fs::coded(
            &os(K::NotFound, "No such file or directory (os error 2)"),
            "/work/old-name.txt",
        ),
        crate::fs::coded(
            &os(K::PermissionDenied, "Permission denied (os error 13)"),
            "/work/locked",
        ),
        crate::fs::coded(
            &os(K::NotADirectory, "Not a directory (os error 20)"),
            "/work/README.md",
        ),
        crate::fs::coded(
            &os(K::IsADirectory, "Is a directory (os error 21)"),
            "/work/src",
        ),
        crate::fs::coded(
            &os(K::AlreadyExists, "File exists (os error 17)"),
            "/work/src",
        ),
        crate::fs::coded(
            &os(K::Other, "Read-only file system (os error 30)"),
            "/work/readonly",
        ),
        atlas_core::exec::spawn_failed(
            "git",
            cwd,
            &os(K::NotFound, "No such file or directory (os error 2)"),
        ),
        atlas_core::exec::spawn_failed(
            "/opt/tools/lint",
            cwd,
            &os(K::PermissionDenied, "Permission denied (os error 13)"),
        ),
        atlas_core::exec::spawn_failed("sh", cwd, &os(K::Other, "Exec format error (os error 8)")),
        // The same OS error when the working folder is the missing one.
        atlas_core::exec::spawn_failed(
            "git",
            "/work/gone",
            &os(K::NotFound, "No such file or directory (os error 2)"),
        ),
        crate::fs::write("/work/a.txt", "***", None).unwrap_err(),
        crate::fs::write("/", "", None).unwrap_err(),
        empty_argv,
        invalid_argument("org", "invalid", "org: not a GitHub login"),
        crate::crew::approval::bypass_disabled(),
        crate::crew::approval::unsupported_engine("codex", crate::crew::store::Mode::Ask),
        crate::crew::approval::refusal("change a permission mode"),
        crate::crew::approval::stale(),
        crate::crew::approval::input_unseen(),
        crate::crew::handlers::status::archived("crewmate-1"),
        crate::crew::github::app::exists(),
        crate::crew::github::app::code_expired(),
        crate::crew::github::app::conversion_failed(503, "GitHub refused the conversion: down"),
        crate::crew::github::app::none(),
        crate::crew::github::app::forbidden(),
        crate::crew::voice::off(),
        crate::crew::voice::not_installed(),
        crate::crew::voice::engine_failed(
            "whisper.cpp (small)",
            "whisper-cli exited with status 1",
        ),
        crate::crew::voice::too_long(),
        crate::crew::voice::bad_audio(),
        crate::crew::voice::forbidden(),
        crate::crew::groups::not_found("g-1a2b"),
        crate::crew::groups::name_taken("Alpha"),
        crate::crew::groups::not_empty("g-1a2b", "Alpha", 2),
        crate::crew::groups::forbidden(),
        crate::crew::groups::slots_over_server(5, 4),
        crate::crew::groups::outside("g-1a2b", "Alpha", "https://github.com/acme/beta"),
        crate::crew::handlers::crewmates::folder_outside("/srv/demo-app"),
        crate::crew::engine_accounts::key_refused(
            "claude",
            "rejected",
            Some(401),
            "the provider refused the key (HTTP 401): check it and add it again",
        ),
        crate::crew::engine_accounts::unsupported(
            "omp",
            "engine",
            "omp takes one sign-in only: it has no accounts to add",
        ),
        crate::crew::engine_accounts::unsupported(
            "codex",
            "isolated_codex",
            "codex subscription accounts cannot be kept where crewmates run as their own Linux user: add an API key account",
        ),
        crate::crew::handlers::capability::forbidden_coded(),
        crate::crew::handlers::capability::not_found_coded("linear"),
        crate::crew::handlers::capability::invalid_coded("definition", "name is not a server name"),
        crate::crew::handlers::capability::core_coded("grant \"x\": ask_user is a core tool"),
        crate::crew::handlers::capability::limit_coded(64),
        crate::crew::handlers::capability::secret_coded("linear", "LINEAR_API_KEY"),
        crate::crew::secrets::unknown("NPM_TOKEN"),
        crate::crew::dry_run::invalid(
            "events",
            "event 2: the crewmate has no enabled trigger of kind webhook to give it to",
        ),
        crate::crew::dry_run::script::newer(2),
        crate::crew::knowledge::not_found("k-1a2b"),
        crate::crew::knowledge::full("team:g-1a2b"),
        crate::crew::knowledge::forbidden(),
        crate::crew::org::team_not_found("t-9f"),
        crate::crew::org::team_name_taken("Builders"),
        crate::crew::org::team_not_empty("t-9f", 2),
        crate::crew::org::forbidden(),
        crate::crew::org::no_group("crewmate-1"),
        crate::crew::org::cross_group("reports_to", "crewmate-2"),
        crate::crew::org::self_report(),
        crate::crew::org::cycle(&["b".to_string(), "a".to_string(), "boss".to_string()]),
        crate::crew::org::too_deep(),
        crate::crew::org::policy_bound("t-9f"),
        crate::crew::audit_chain::forbidden(),
        crate::crew::audit_chain::key_unavailable(&os(
            K::PermissionDenied,
            "Permission denied (os error 13)",
        )),
        crate::crew::recruit::engine_failed("claude", "claude took over 45s"),
        crate::crew::recruit::unsupported_engine("codex"),
        crate::crew::triggers::manual::not_found("crew-1", "nightly"),
        crate::crew::triggers::manual::disabled("crew-1", "nightly"),
        crate::crew::triggers::manual::held(),
        crate::crew::triggers::manual::skipped(crate::crew::triggers::gate::Reason::Cooldown),
        crate::crew::members::forbidden(
            crate::crew::members::Role::Viewer,
            crate::crew::members::Ability::Secrets,
        ),
        crate::crew::members::forbidden(
            crate::crew::members::Role::Viewer,
            crate::crew::members::Ability::Task,
        ),
        // What a member's phone hears for a policy, a secret or a member call (it used to be "not available on mobile").
        crate::crew::members::forbidden(
            crate::crew::members::Role::Operator,
            crate::crew::members::Ability::Secrets,
        ),
        crate::crew::members::forbidden(
            crate::crew::members::Role::Operator,
            crate::crew::members::Ability::Policy,
        ),
        crate::crew::members::forbidden(
            crate::crew::members::Role::Operator,
            crate::crew::members::Ability::Members,
        ),
        // Somebody who is on the server for some of its projects.
        crate::crew::members::whole_server(
            crate::crew::members::Role::Operator,
            crate::crew::members::Ability::Settings,
        ),
        crate::crew::members::unknown("m-1a2b3c4d"),
        crate::crew::members::not_found("m-1a2b3c4d"),
        crate::crew::members::owner_fixed("role"),
        crate::crew::routing::Answered {
            member: "m-1a2b3c4d".into(),
            name: "Ana".into(),
            at: 1_772_452_920,
            device: None,
            kind: Default::default(),
            via: None,
        }
        .coded(),
        crate::crew::routing::end_user_only(&crate::crew::author::Author {
            kind: crate::crew::author::AuthorKind::EndUser,
            id: "koatla:u-42".into(),
            name: "Eduardo".into(),
            via: Some("Koatla".into()),
        }),
        crate::mobile::forbidden(crate::mobile::Scope::TermWrite),
        crate::crew::members::invites::invalid(),
        crate::crew::members::invites::ended_coded(
            crate::crew::members::invites::State::Expired,
            serde_json::json!({"server": "box", "owner": "Ana"}),
        ),
        crate::crew::members::invites::ended_coded(
            crate::crew::members::invites::State::Redeemed,
            serde_json::json!({"server": "box"}),
        ),
        crate::crew::members::invites::ended_coded(
            crate::crew::members::invites::State::Revoked,
            serde_json::json!({"server": "box", "owner": "Ana"}),
        ),
        crate::crew::members::invites::ended_coded(
            crate::crew::members::invites::State::Locked,
            serde_json::json!({"server": "box", "owner": "Ana"}),
        ),
        crate::crew::members::invites::not_found("i-1a2b3c4d"),
        crate::crew::members::invites::not_pending(
            "i-1a2b3c4d",
            crate::crew::members::invites::State::Redeemed,
        ),
        crate::crew::members::invites::github_failure("luan-dev", "unknown"),
        crate::crew::members::invites::github_failure("luan-dev", "unreachable"),
        atlas_core::worktree_lock::locked(
            "/work/shop-wt/fix-login",
            "owner=session:01a2490f guard work",
        ),
        atlas_core::worktree_lock::locked("/work/shop-wt/fix-login", "do not touch"),
        crate::pty::input::full("p1"),
    ];
    let mut chats = crate::chat::error::samples();
    chats.push(Coded::new(
        REQUEST_TOO_LARGE,
        serde_json::json!({ "max": MAX_LINE_BYTES }),
        "too large",
    ));
    chats.extend(crate::agents::serve::samples());
    chats.push(crate::pane_files::refused(
        crate::pane_files::CREWMATE,
        "p1",
    ));
    chats.push(crate::pane_files::refused(crate::pane_files::ENDED, "p1"));
    for failure in [
        crate::crew::attachments::too_big("notes.pdf"),
        crate::crew::attachments::too_many(4, "a task takes at most 4 files, got 5".into()),
    ] {
        let atlas_core::progress::Failure::Coded(c) = failure else {
            panic!("no code");
        };
        chats.push(c);
    }
    chats.push(crate::agent_input::refused("p1", "needs_person"));
    chats.push(crate::mail::sample());
    chats.extend(crate::channels::samples());
    chats.extend(crate::computers::samples());
    chats.extend(crate::clone::samples());
    chats.extend(crate::care::samples());
    chats.push(Coded::new(
        UPDATING,
        serde_json::json!({}),
        "hostd is updating: ask again",
    ));
    let errors: Vec<Value> = samples
        .iter()
        .chain(&chats)
        .map(|c| {
            let v: Value = serde_json::from_str(&reply_failure(1, Err(c.clone().into()))).unwrap();
            assert_eq!(v["error"], c.message.as_str(), "the text is the old one");
            let e = crate::client::reply_error(&v);
            let got = e
                .downcast_ref::<Coded>()
                .expect("the client reads the code")
                .wire();
            assert_eq!(got, c.wire(), "the reply keeps code, args and text");
            got
        })
        .collect();
    for code in REPLY_CODES {
        assert!(
            errors.iter().any(|e| e["code"] == *code),
            "no sample for {code}"
        );
    }
    for e in &errors {
        assert!(
            REPLY_CODES.contains(&e["code"].as_str().unwrap()),
            "{e} is not in REPLY_CODES"
        );
    }
    let value = serde_json::json!({"codes": REPLY_CODES, "errors": errors});

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/hostd/hostd-reply-errors.json");
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(
        &mut buf,
        serde_json::ser::PrettyFormatter::with_indent(b"\t"),
    );
    serde::Serialize::serialize(&value, &mut ser).unwrap();
    let fresh = String::from_utf8(buf).unwrap() + "\n";
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, &fresh).unwrap();
    }
    let committed: Value = serde_json::from_str(
        &std::fs::read_to_string(&path).expect("fixture missing: UPDATE_FIXTURES=1"),
    )
    .unwrap();
    assert_eq!(
        committed, value,
        "stale fixture: re-run with UPDATE_FIXTURES=1"
    );
}
