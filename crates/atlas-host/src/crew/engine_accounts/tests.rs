//! Engine accounts: the store, the environment that points a CLI at an account, and the holds.

use super::*;
use crate::crew::engine_login::find;
use crate::crew::spawn::layout::Isolated;

fn store() -> (tempfile::TempDir, Accounts) {
    let dir = tempfile::tempdir().unwrap();
    let a = Accounts::new(dir.path());
    (dir, a)
}

fn claude() -> &'static Engine {
    find("claude").unwrap()
}

fn codex() -> &'static Engine {
    find("codex").unwrap()
}

#[test]
fn a_label_is_one_to_forty_characters_unique_per_engine_without_regard_to_case() {
    let (_d, a) = store();
    assert_eq!(
        a.add("claude", "  ", Kind::Subscription, 1),
        Err(AddError::Label("empty"))
    );
    assert_eq!(
        a.add("claude", &"x".repeat(41), Kind::Subscription, 1),
        Err(AddError::Label("long"))
    );
    assert_eq!(
        a.add("claude", "a\nb", Kind::Subscription, 1),
        Err(AddError::Label("invalid"))
    );
    a.add("claude", "Work Claude", Kind::Subscription, 1)
        .unwrap();
    assert_eq!(
        a.add("claude", "work claude", Kind::ApiKey, 2),
        Err(AddError::Label("taken"))
    );
    // Another engine may use the same label, and 40 characters are fine.
    a.add("codex", "Work Claude", Kind::Subscription, 3)
        .unwrap();
    a.add("claude", &"y".repeat(40), Kind::Subscription, 4)
        .unwrap();
}

#[test]
fn an_engine_has_at_most_seven_added_accounts_beside_the_default_one() {
    let (_d, a) = store();
    for i in 0..MAX_PER_ENGINE - 1 {
        a.add("claude", &format!("acc {i}"), Kind::Subscription, 1)
            .unwrap();
    }
    assert_eq!(
        a.add("claude", "one more", Kind::Subscription, 1),
        Err(AddError::Full)
    );
    assert_eq!(a.list("claude").len(), MAX_PER_ENGINE - 1);
    a.add("codex", "other engine", Kind::Subscription, 1)
        .unwrap();
}

#[test]
fn accounts_and_holds_survive_a_restart_and_a_removed_account_takes_its_folder_and_hold_along() {
    let dir = tempfile::tempdir().unwrap();
    let a = Accounts::new(dir.path());
    let acc = a.add("claude", "Work Claude", Kind::ApiKey, 5).unwrap();
    a.set_key(&acc.id, "sk-ant-secret-value").unwrap();
    a.hold(
        "claude",
        &acc.id,
        Hold {
            until: 99,
            known: true,
            code: "crew.engine.usage_limit".into(),
            since: 1,
        },
    );
    a.hold(
        "claude",
        DEFAULT,
        Hold {
            until: 77,
            known: false,
            code: "crew.engine.usage_limit".into(),
            since: 1,
        },
    );
    let b = Accounts::new(dir.path());
    assert_eq!(b.get(&acc.id), Some(acc.clone()));
    assert_eq!(b.hold_of("claude", &acc.id, 50).map(|h| h.until), Some(99));
    assert_eq!(b.hold_of("claude", DEFAULT, 50).map(|h| h.until), Some(77));
    assert_eq!(b.key(&acc.id).as_deref(), Some("sk-ant-secret-value"));
    // A hold that ended is no hold, and is dropped.
    assert_eq!(b.hold_of("claude", DEFAULT, 77), None);
    assert!(!b.release("claude", DEFAULT));

    assert_eq!(
        b.remove(&acc.id).unwrap().map(|g| g.label),
        Some("Work Claude".to_string())
    );
    assert!(!dir.path().join("engine-accounts").join(&acc.id).exists());
    assert_eq!(b.hold_of("claude", &acc.id, 50), None);
    assert_eq!(b.remove(&acc.id).unwrap(), None);
    assert_eq!(Accounts::new(dir.path()).get(&acc.id), None);
}

#[cfg(unix)]
#[test]
fn a_key_and_the_folder_of_an_account_are_readable_by_hostds_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let (d, a) = store();
    let acc = a.add("claude", "Key", Kind::ApiKey, 1).unwrap();
    a.set_key(&acc.id, "sk-ant-0123456789").unwrap();
    let folder = d.path().join("engine-accounts").join(&acc.id);
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&folder.join("key")), 0o600);
    assert_eq!(
        mode(&d.path().join("engine-accounts").join("index.json")),
        0o600
    );
}

fn env_of(v: Vec<(String, String)>) -> std::collections::BTreeMap<String, String> {
    v.into_iter().collect()
}

#[test]
fn a_subscription_account_is_pointed_at_a_folder_of_its_own_and_an_api_key_account_is_given_its_key()
 {
    let (d, a) = store();
    let sub = a.add("claude", "Work", Kind::Subscription, 1).unwrap();
    let key = a.add("claude", "Key", Kind::ApiKey, 1).unwrap();
    a.set_key(&key.id, "sk-ant-0123456789").unwrap();
    let folder = |id: &str| d.path().join("engine-accounts").join(id).join("claude");

    let env = env_of(a.env_for(claude(), &sub, None).unwrap());
    assert_eq!(env["CLAUDE_CONFIG_DIR"], folder(&sub.id).to_string_lossy());
    assert!(!env.contains_key("ANTHROPIC_API_KEY"));
    assert!(
        folder(&sub.id).is_dir(),
        "the CLI needs the directory to exist"
    );

    let env = env_of(a.env_for(claude(), &key, None).unwrap());
    assert_eq!(env["ANTHROPIC_API_KEY"], "sk-ant-0123456789");
    assert_eq!(
        env["CLAUDE_CONFIG_DIR"],
        folder(&key.id).to_string_lossy(),
        "its sessions are its own"
    );

    // Codex takes its key in both the names it reads.
    let ck = a.add("codex", "Key", Kind::ApiKey, 1).unwrap();
    a.set_key(&ck.id, "sk-openai-0123456789").unwrap();
    let env = env_of(a.env_for(codex(), &ck, None).unwrap());
    assert_eq!(env["CODEX_API_KEY"], "sk-openai-0123456789");
    assert_eq!(env["OPENAI_API_KEY"], "sk-openai-0123456789");
    assert!(env["CODEX_HOME"].ends_with("codex"));
}

#[test]
fn an_account_whose_key_is_gone_says_so_instead_of_running_on_another_sign_in() {
    let (_d, a) = store();
    let key = a.add("claude", "Key", Kind::ApiKey, 1).unwrap();
    let e = a.env_for(claude(), &key, None).unwrap_err();
    assert!(
        e.contains("Key") && e.contains("add the account again"),
        "{e}"
    );
}

#[test]
fn an_isolated_crewmate_signs_an_account_in_inside_its_own_home_and_gets_no_folder_of_hostds() {
    let (d, a) = store();
    let iso = Isolated::under("/srv/cm", "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b").unwrap();
    let sub = a.add("claude", "Work", Kind::Subscription, 1).unwrap();
    let env = env_of(a.env_for(claude(), &sub, Some(&iso)).unwrap());
    let want = iso
        .home()
        .join(".atlas-accounts")
        .join(&sub.id)
        .join("claude");
    assert_eq!(env["CLAUDE_CONFIG_DIR"], want.to_string_lossy());
    assert!(
        !env["CLAUDE_CONFIG_DIR"].starts_with(&*d.path().to_string_lossy()),
        "hostd's folder is never given to a crewmate"
    );
    // An API key goes in the environment of the turn, never into a file the crewmate could read.
    let key = a.add("claude", "Key", Kind::ApiKey, 1).unwrap();
    a.set_key(&key.id, "sk-ant-0123456789").unwrap();
    let env = env_of(a.env_for(claude(), &key, Some(&iso)).unwrap());
    assert_eq!(env["ANTHROPIC_API_KEY"], "sk-ant-0123456789");
}

// Where crewmates run as their own users, codex keeps its sign-in in the home hostd seals (the gate's files are there): a second
// sign-in cannot sit beside it, and the account says why instead of running on the wrong one. A key account needs none.
#[test]
fn a_codex_subscription_account_is_refused_for_an_isolated_crewmate_and_a_key_account_is_not() {
    let (_d, a) = store();
    let iso = Isolated::under("/srv/cm", "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b").unwrap();
    let sub = a.add("codex", "Plan", Kind::Subscription, 1).unwrap();
    let e = a.env_for(codex(), &sub, Some(&iso)).unwrap_err();
    assert!(e.contains("API key"), "{e}");
    let key = a.add("codex", "Key", Kind::ApiKey, 1).unwrap();
    a.set_key(&key.id, "sk-openai-0123456789").unwrap();
    let env = env_of(a.env_for(codex(), &key, Some(&iso)).unwrap());
    assert_eq!(env["CODEX_API_KEY"], "sk-openai-0123456789");
    assert!(
        !env.contains_key("CODEX_HOME"),
        "the sealed home is the one hostd sets"
    );
}

#[test]
fn an_engine_that_takes_one_sign_in_has_no_environment_for_an_account() {
    let (_d, a) = store();
    let acc = Account {
        id: "acc-1".into(),
        engine: "omp".into(),
        label: "x".into(),
        kind: Kind::Subscription,
        created_at: 1,
    };
    assert!(a.env_for(find("omp").unwrap(), &acc, None).is_err());
}

// Every key is a secret of the audit's scrubber: a line that carries one says `[secret:..]`.
#[test]
fn every_api_key_of_the_server_is_a_secret_the_audit_scrubs() {
    let dir = tempfile::tempdir().unwrap();
    let a = Accounts::new(dir.path());
    let acc = a.add("claude", "Key", Kind::ApiKey, 1).unwrap();
    a.set_key(&acc.id, "sk-ant-0123456789abcdef").unwrap();
    let secrets = key_secrets(dir.path());
    assert_eq!(secrets.len(), 1);
    assert_eq!(secrets[0].1, "sk-ant-0123456789abcdef");
    // A second key is seen as soon as it is written, and a removed one is not scrubbed for ever.
    let b = a.add("codex", "Key", Kind::ApiKey, 1).unwrap();
    a.set_key(&b.id, "sk-openai-fedcba9876543210").unwrap();
    assert_eq!(key_secrets(dir.path()).len(), 2);
    a.remove(&acc.id).unwrap();
    let left = key_secrets(dir.path());
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1, "sk-openai-fedcba9876543210");
}
