//! What a group carries for its members (#805) through a real hostd: its instructions in the prompt of every
//! member's next task, its secrets in their agents' environment, the defaults a new member starts from, and that
//! a secret's value is in no reply, audit line, event or export.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::store::{CrewStore, archive};
use crate::mobile::{Scope, required_scope};
use crate::protocol::HostCmd;

const GROUP_TOKEN: &str = "ghp_group_token_Zk3919";
const OWN_TOKEN: &str = "ghp_own_token_Qx7712";
const OTHER_SECRET: &str = "stripe_group_key_Wm5503";

/// Clears the process-wide engine override when the test ends, pass or fail.
struct Engine(#[allow(dead_code)] tokio::sync::MutexGuard<'static, ()>);

impl Engine {
    async fn new(bin: &Path) -> Self {
        let lock = lock_agent_bin().await;
        crate::crew::engine::set_test_engine_bin(Some(&bin.to_string_lossy()));
        Self(lock)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        crate::crew::engine::set_test_engine_bin(None);
    }
}

/// A fake engine: what its agent was given (the prompt, the environment) goes to `<dir>/prompt-<crewmate>` and
/// `<dir>/env-<crewmate>`, then it answers.
fn recording_engine(dir: &Path) -> std::path::PathBuf {
    let script = format!(
        r#"for last; do :; done
printf '%s' "$last" > "{d}/prompt-$ATLAS_CREWMATE_ID"
env > "{d}/env-$ATLAS_CREWMATE_ID"
printf '{{"type":"result","session_id":"s1","result":"ok","is_error":false}}\n'
exit 0"#,
        d = dir.display()
    );
    fake_agent(dir, "recording-engine", &script)
}

async fn group(client: &HostClient, name: &str) -> String {
    client
        .call("group_create", json!({"name": name}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn member(client: &HostClient, name: &str, role: &str, group: &str) -> String {
    client
        .call(
            "crewmate_create",
            json!({"name": name, "role": role, "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}, "group": group}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Run one task to done and return what the agent was given: `(prompt, env)`.
async fn run(
    client: &HostClient,
    dir: &Path,
    id: &str,
    text: &str,
) -> (String, BTreeMap<String, String>) {
    let t = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": text, "source": "test"}),
        )
        .await
        .unwrap();
    let task = t["task"]["id"].as_str().unwrap();
    wait_task_state(client, id, task, "done", atlas_core::scaling::HANG).await;
    let prompt = std::fs::read_to_string(dir.join(format!("prompt-{id}"))).unwrap();
    let env = std::fs::read_to_string(dir.join(format!("env-{id}")))
        .unwrap()
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    (prompt, env)
}

async fn crewmate(client: &HostClient, id: &str) -> Value {
    client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .cloned()
        .unwrap()
}

// Acceptance: editing the group's instructions changes the next task of every member and touches no role.
#[tokio::test(flavor = "multi_thread")]
async fn editing_the_group_instructions_changes_the_next_task_of_every_member() {
    let tmp = tempfile::tempdir().unwrap();
    let _e = Engine::new(&recording_engine(tmp.path())).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Reporting").await;
    let a = member(&client, "Aria", "You write the weekly report.", &g).await;
    let b = member(&client, "Bo", "You review reports.", &g).await;
    let outside = client
        .call(
            "crewmate_create",
            json!({"name": "Cy", "role": "You are alone.", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (prompt, _) = run(&client, tmp.path(), &a, "first").await;
    assert!(
        !prompt.contains("RULE-ONE"),
        "no instructions yet: {prompt}"
    );

    client
        .call(
            "group_instructions_set",
            json!({"id": g, "text": "RULE-ONE: reports are in Portuguese."}),
        )
        .await
        .unwrap();
    for (id, role) in [
        (&a, "You write the weekly report."),
        (&b, "You review reports."),
    ] {
        let (prompt, _) = run(&client, tmp.path(), id, "second").await;
        let (rules, rest) = (
            prompt
                .find("RULE-ONE")
                .expect("the group's rule is in the prompt"),
            prompt.find(role).expect("the role is in the prompt"),
        );
        assert!(
            rules < rest,
            "the group's text comes before the role: {prompt}"
        );
        assert_eq!(
            crewmate(&client, id).await["role"],
            role,
            "no role was touched"
        );
    }

    // Edit again: the very next task reads the new text, not a cached one.
    client
        .call(
            "group_instructions_set",
            json!({"id": g, "text": "RULE-TWO: use the staging database."}),
        )
        .await
        .unwrap();
    let (prompt, _) = run(&client, tmp.path(), &b, "third").await;
    assert!(
        prompt.contains("RULE-TWO") && !prompt.contains("RULE-ONE"),
        "{prompt}"
    );

    // A crewmate of no group gets none of it.
    let (prompt, _) = run(&client, tmp.path(), &outside, "alone").await;
    assert!(!prompt.contains("RULE-"), "{prompt}");

    // Blank removes them.
    client
        .call("group_instructions_set", json!({"id": g, "text": "  \n"}))
        .await
        .unwrap();
    let (prompt, _) = run(&client, tmp.path(), &a, "fourth").await;
    assert!(!prompt.contains("RULE-"), "{prompt}");
    let read = client
        .call("group_instructions", json!({"id": g}))
        .await
        .unwrap();
    assert_eq!(read["text"], "");
    client.call("shutdown", json!({})).await.ok();
}

// Acceptance: a 2000-character role with 3000 characters of group instructions is accepted, the prompt has both.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_role_and_long_group_instructions_are_both_in_the_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let _e = Engine::new(&recording_engine(tmp.path())).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Long").await;
    let instructions = format!("{}END-OF-GROUP", "g".repeat(3000 - "END-OF-GROUP".len()));
    assert_eq!(instructions.chars().count(), 3000);
    client
        .call(
            "group_instructions_set",
            json!({"id": g, "text": instructions}),
        )
        .await
        .unwrap();
    let role = format!("{}END-OF-ROLE", "r".repeat(2000 - "END-OF-ROLE".len()));
    assert_eq!(role.chars().count(), 2000);
    let id = member(&client, "Full", &role, &g).await;

    let (prompt, _) = run(&client, tmp.path(), &id, "go").await;
    assert!(
        prompt.contains(&instructions),
        "all 3000 characters of the group's text"
    );
    assert!(prompt.contains(&role), "all 2000 characters of the role");

    // The role's own cap is unchanged by the group.
    let e = client
        .call(
            "crewmate_update",
            json!({"id": id, "role": "r".repeat(2001)}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("2000"), "{e:#}");
    // And the group's text has a cap of its own.
    let e = client
        .call(
            "group_instructions_set",
            json!({"id": g, "text": "x".repeat(10_001)}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("10000"), "{e:#}");
    let kept = client
        .call("group_instructions", json!({"id": g}))
        .await
        .unwrap();
    assert_eq!(
        kept["text"],
        instructions.as_str(),
        "a refused edit changes nothing"
    );
    client.call("shutdown", json!({})).await.ok();
}

// Acceptance: a member's own GITHUB_TOKEN overrides the group's in the agent's environment; one without gets the
// group's. The group's other secrets reach both.
#[tokio::test(flavor = "multi_thread")]
async fn a_members_secret_beats_the_groups_and_one_without_gets_the_groups() {
    let tmp = tempfile::tempdir().unwrap();
    let _e = Engine::new(&recording_engine(tmp.path())).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Keys").await;
    let (own, plain) = (
        member(&client, "Own", "r", &g).await,
        member(&client, "Plain", "r", &g).await,
    );
    for (key, value) in [("GITHUB_TOKEN", GROUP_TOKEN), ("STRIPE_KEY", OTHER_SECRET)] {
        client
            .call(
                "group_secret_set",
                json!({"mode": "env", "id": g, "key": key, "value": value}),
            )
            .await
            .unwrap();
    }
    client
        .call(
            "crewmate_secret_set",
            json!({"mode": "env", "id": own, "key": "GITHUB_TOKEN", "value": OWN_TOKEN}),
        )
        .await
        .unwrap();

    let (_, env) = run(&client, tmp.path(), &own, "go").await;
    assert_eq!(env["GITHUB_TOKEN"], OWN_TOKEN, "the member's own wins");
    assert_eq!(
        env["STRIPE_KEY"], OTHER_SECRET,
        "the group's other secret still arrives"
    );
    let (_, env) = run(&client, tmp.path(), &plain, "go").await;
    assert_eq!(
        env["GITHUB_TOKEN"], GROUP_TOKEN,
        "no own secret: the group's"
    );

    // Removing the group's secret takes it away from the next task; the member's own stays.
    client
        .call(
            "group_secret_delete",
            json!({"id": g, "key": "GITHUB_TOKEN"}),
        )
        .await
        .unwrap();
    let (_, env) = run(&client, tmp.path(), &plain, "again").await;
    assert!(
        !env.contains_key("GITHUB_TOKEN"),
        "{:?}",
        env.get("GITHUB_TOKEN")
    );
    let (_, env) = run(&client, tmp.path(), &own, "again").await;
    assert_eq!(env["GITHUB_TOKEN"], OWN_TOKEN);

    // A crewmate moved out of the group no longer gets its secrets.
    client
        .call("crewmate_set_group", json!({"id": plain, "group": null}))
        .await
        .unwrap();
    let (_, env) = run(&client, tmp.path(), &plain, "out").await;
    assert!(!env.contains_key("STRIPE_KEY"));
    client.call("shutdown", json!({})).await.ok();
}

/// Every file under `dir` that is not a secrets file, as text: where a value could leak to.
fn files_outside_secrets(dir: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let kind = e.file_type().unwrap();
            if kind.is_dir() {
                // The checkout and the agents' scratch hold what an agent wrote, not hostd's own output.
                if name != "work" && name != "bin" {
                    stack.push(p);
                }
            } else if kind.is_file()
                && name != "secrets.json"
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                out.push((p.display().to_string(), text));
            }
        }
    }
    out
}

// Acceptance: a group secret appears in no reply, no audit line, no event and no export without secrets; names
// are listed, values never. Also: the file is owner-only and the export with secrets does carry it.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_secret_value_is_in_no_reply_audit_event_or_export() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let _e = Engine::new(&recording_engine(tmp.path())).await;
    let client = daemon(&dir).await;
    let watcher = HostClient::connect_dir(&dir, "watcher").await.unwrap();
    let mut events = watcher.events();
    let g = group(&client, "Vault").await;
    let id = member(&client, "Aria", "r", &g).await;
    client
        .call(
            "group_instructions_set",
            json!({"id": g, "text": "Be careful."}),
        )
        .await
        .unwrap();

    let mut replies = vec![];
    replies.push(
        client
            .call(
                "group_secret_set",
                json!({"mode": "env", "id": g, "key": "GITHUB_TOKEN", "value": GROUP_TOKEN}),
            )
            .await
            .unwrap(),
    );
    replies.push(
        client
            .call(
                "group_secret_set",
                json!({"mode": "env", "id": g, "key": "STRIPE_KEY", "value": OTHER_SECRET}),
            )
            .await
            .unwrap(),
    );
    let names = client
        .call("group_secrets", json!({"id": g}))
        .await
        .unwrap();
    // `names` is what a client from before leases reads; `secrets` carries the delivery and the state.
    assert_eq!(names["names"], json!(["GITHUB_TOKEN", "STRIPE_KEY"]));
    assert_eq!(names["secrets"][0]["mode"], "env");
    replies.push(names);
    replies.push(client.call("group_list", json!({})).await.unwrap());
    replies.push(
        client
            .call("group_instructions", json!({"id": g}))
            .await
            .unwrap(),
    );
    replies.push(client.call("crewmate_list", json!({})).await.unwrap());
    replies.push(
        client
            .call("crew_audit", json!({"limit": 500}))
            .await
            .unwrap(),
    );
    // A member whose agent echoes the group's token into its own audit (a tool call) gets it redacted by name.
    let (_, env) = run(&client, tmp.path(), &id, "go").await;
    assert_eq!(env["GITHUB_TOKEN"], GROUP_TOKEN);
    replies.push(
        client
            .call("crewmate_audit", json!({"id": id, "limit": 500}))
            .await
            .unwrap(),
    );
    for secret in [GROUP_TOKEN, OTHER_SECRET] {
        for r in &replies {
            assert!(
                !r.to_string().contains(secret),
                "a reply leaks {secret}: {r}"
            );
        }
    }

    // The audit names the secret, never its value.
    let set = client
        .call(
            "crew_audit",
            json!({"limit": 50, "kind": "group_secret_set"}),
        )
        .await
        .unwrap();
    let mut audited: Vec<&str> = set["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    audited.sort_unstable();
    assert_eq!(audited, ["GITHUB_TOKEN", "STRIPE_KEY"]);

    // No event carries it: drain what the watcher saw.
    let mut seen = vec![];
    while let Ok(Ok(line)) = tokio::time::timeout(Duration::from_millis(300), events.recv()).await {
        seen.push((*line).to_string());
    }
    assert!(seen.iter().any(|l| l.contains("group_changed")), "{seen:?}");
    for secret in [GROUP_TOKEN, OTHER_SECRET] {
        assert!(
            !seen.iter().any(|l| l.contains(secret)),
            "an event leaks {secret}"
        );
    }

    // On disk: only `secrets.json` holds a value, and only its owner reads it.
    use std::os::unix::fs::PermissionsExt;
    let secrets = dir.join("groups").join(&g).join("secrets.json");
    assert_eq!(
        std::fs::metadata(&secrets).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let stored: Value = serde_json::from_slice(&std::fs::read(&secrets).unwrap()).unwrap();
    assert_eq!(stored["GITHUB_TOKEN"], GROUP_TOKEN);
    for (path, text) in files_outside_secrets(&dir) {
        for secret in [GROUP_TOKEN, OTHER_SECRET] {
            assert!(!text.contains(secret), "{path} holds {secret}");
        }
    }

    // The export without secrets has the group, the instructions and no value; with secrets, the file.
    let store = CrewStore::new(&dir);
    let archive_text = |with_secrets: bool| {
        let mut buf = Vec::new();
        archive::export(&store, &[], &[], with_secrets, &mut buf).unwrap();
        let mut found = vec![];
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(buf.as_slice()));
        for entry in tar.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().to_string_lossy().into_owned();
            let mut data = String::new();
            std::io::Read::read_to_string(&mut entry, &mut data).unwrap();
            found.push((path, data));
        }
        found
    };
    let plain = archive_text(false);
    assert!(
        plain
            .iter()
            .any(|(p, d)| p.ends_with("instructions.md") && d == "Be careful."),
        "{:?}",
        plain.iter().map(|(p, _)| p).collect::<Vec<_>>()
    );
    for (path, data) in &plain {
        for secret in [GROUP_TOKEN, OTHER_SECRET] {
            assert!(
                !data.contains(secret),
                "{path} of the plain export holds {secret}"
            );
        }
        assert!(!path.ends_with("secrets.json"), "{path}");
    }
    let with = archive_text(true);
    let carried = with
        .iter()
        .find(|(p, _)| p == &format!("groups/{g}/secrets.json"))
        .expect("--with-secrets carries the group's secrets");
    assert!(carried.1.contains(GROUP_TOKEN));
    client.call("shutdown", json!({})).await.ok();
}

// A group export carries its instructions and defaults to another server; its secrets only when asked for.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_carries_instructions_and_defaults_and_secrets_only_when_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let (a_dir, b_dir, c_dir) = (
        tmp.path().join("a"),
        tmp.path().join("b"),
        tmp.path().join("c"),
    );
    let a = daemon(&a_dir).await;
    let g = group(&a, "Move me").await;
    member(&a, "Aria", "r", &g).await;
    a.call(
        "group_instructions_set",
        json!({"id": g, "text": "Portable rules."}),
    )
    .await
    .unwrap();
    a.call(
        "group_defaults_set",
        json!({"id": g, "defaults": {"mode": "edits", "authors": ["owner"]}}),
    )
    .await
    .unwrap();
    a.call(
        "group_secret_set",
        json!({"mode": "env", "id": g, "key": "K", "value": GROUP_TOKEN}),
    )
    .await
    .unwrap();
    let src = CrewStore::new(&a_dir);
    for (dst_dir, with_secrets) in [(&b_dir, false), (&c_dir, true)] {
        let mut buf = Vec::new();
        archive::export(&src, &[], &[], with_secrets, &mut buf).unwrap();
        let dst = CrewStore::new(dst_dir);
        let report = archive::import(&dst, buf.as_slice(), false).unwrap();
        let new = &report.groups[0].new_id;
        assert_eq!(dst.group_instructions(new), "Portable rules.");
        let defaults = dst.group_defaults(new);
        assert_eq!(defaults.mode.map(|m| m.as_str()), Some("edits"));
        assert_eq!(defaults.authors, Some(vec!["owner".to_string()]));
        assert_eq!(
            dst.group_secret_env(new).get("K").map(String::as_str),
            with_secrets.then_some(GROUP_TOKEN),
            "secrets travel only with --with-secrets"
        );
    }
    a.call("shutdown", json!({})).await.ok();
}

// Acceptance: a crewmate created in a group gets the group's mode, engine, model and authors; one that names its
// own keeps them; an existing member keeps what it had when the defaults change.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_created_in_a_group_gets_its_defaults_never_retroactively() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Defaults").await;
    let before = client
        .call(
            "crewmate_create",
            json!({"name": "Early", "role": "r", "agent": "claude", "group": g}),
        )
        .await
        .unwrap();
    let early = before["id"].as_str().unwrap().to_string();
    let early_before = crewmate(&client, &early).await;

    let set = client
        .call(
            "group_defaults_set",
            json!({"id": g, "defaults": {
                "mode": "edits",
                "engine": {"kind": "claude", "model": "opus-9"},
                "authors": ["owner", "member"],
            }}),
        )
        .await
        .unwrap();
    assert_eq!(set["defaults"]["mode"], "edits");
    let listed = client.call("group_list", json!({})).await.unwrap();
    assert_eq!(listed["groups"][0]["defaults"], set["defaults"]);

    // Created later, naming only the group: everything comes from it.
    let created = client
        .call(
            "crewmate_create",
            json!({"name": "Late", "role": "r", "agent": "claude", "group": g}),
        )
        .await
        .unwrap();
    let late = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["group"], g.as_str());
    let late_now = crewmate(&client, &late).await;
    assert_eq!(late_now["group"], g.as_str(), "it is a member");
    assert_eq!(late_now["mode"], "edits");
    assert_eq!(late_now["engine"]["kind"], "claude");
    let stored = crate::crew::store::CrewStore::new(&tmp.path().join("hostd"))
        .load_crewmate(&late)
        .unwrap();
    assert_eq!(stored.engine.unwrap().model.as_deref(), Some("opus-9"));

    // Its automations default to the group's authors; one that names its own keeps them.
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": late, "triggers": [
                {"id": "t1", "kind": {"type": "github", "repo": "acme/r", "events": ["pr_opened"]},
                 "enabled": true, "prompt": "p"},
                {"id": "t2", "kind": {"type": "github", "repo": "acme/r", "events": ["pr_opened"],
                                       "authors": ["anyone"]},
                 "enabled": true, "prompt": "p"},
            ]}),
        )
        .await
        .unwrap();
    let triggers = crewmate(&client, &late).await["triggers"].clone();
    assert_eq!(triggers[0]["kind"]["authors"], json!(["owner", "member"]));
    assert_eq!(triggers[1]["kind"]["authors"], json!(["anyone"]));

    // Not retroactive: the member that existed keeps what it had, and its automations the built-in authors.
    let early_after = crewmate(&client, &early).await;
    assert_eq!(early_after["mode"], early_before["mode"]);
    assert_eq!(early_after["engine"], early_before["engine"]);
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": early, "triggers": [
                {"id": "t1", "kind": {"type": "github", "repo": "acme/r", "events": ["pr_opened"]},
                 "enabled": true, "prompt": "p"},
            ]}),
        )
        .await
        .unwrap();
    assert_eq!(
        crewmate(&client, &early).await["triggers"][0]["kind"]["authors"],
        json!(["owner", "member", "collaborator"])
    );

    // What the request names wins over the group's.
    let own = client
        .call(
            "crewmate_create",
            json!({"name": "Own", "role": "r", "agent": "claude", "approval": "ask", "group": g}),
        )
        .await
        .unwrap();
    assert_eq!(
        crewmate(&client, own["id"].as_str().unwrap()).await["mode"],
        "ask"
    );

    // Changing the defaults again changes nobody that exists.
    client
        .call(
            "group_defaults_set",
            json!({"id": g, "defaults": {"mode": "ask"}}),
        )
        .await
        .unwrap();
    assert_eq!(crewmate(&client, &late).await["mode"], "edits");

    // Created outside any group: the crew's own rule, nothing from a group.
    let free = client
        .call(
            "crewmate_create",
            json!({"name": "Free", "role": "r", "agent": "claude"}),
        )
        .await
        .unwrap();
    assert!(free.get("group").is_none());
    client.call("shutdown", json!({})).await.ok();
}

// A default that no crewmate could start with is refused when it is set, not at the next create; a group that
// does not exist is refused by create and by every command.
#[tokio::test(flavor = "multi_thread")]
async fn bad_defaults_and_unknown_groups_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Strict").await;
    for defaults in [
        json!({"mode": "yolo"}),
        json!({"engine": {"kind": "emacs"}}),
        json!({"authors": []}),
        json!({"authors": ["everyone"]}),
        // codex cannot ask: only `bypass` is a mode it can start in.
        json!({"mode": "ask", "engine": {"kind": "codex"}}),
    ] {
        let e = client
            .call("group_defaults_set", json!({"id": g, "defaults": defaults}))
            .await
            .expect_err(&defaults.to_string());
        assert!(!format!("{e:#}").is_empty());
        let listed = client.call("group_list", json!({})).await.unwrap();
        assert_eq!(
            listed["groups"][0]["defaults"],
            json!({}),
            "{defaults}: nothing was stored"
        );
    }
    let e = client
        .call(
            "crewmate_create",
            json!({"name": "X", "role": "r", "agent": "claude", "group": "nope"}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("not found"), "{e:#}");
    assert!(
        client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
            .as_array()
            .unwrap()
            .is_empty(),
        "no crewmate was made for a group that is not there"
    );
    for (cmd, args) in [
        ("group_instructions", json!({"id": "nope"})),
        ("group_instructions_set", json!({"id": "nope", "text": "t"})),
        ("group_secrets", json!({"id": "nope"})),
        (
            "group_secret_set",
            json!({"mode": "env", "id": "nope", "key": "K", "value": "v"}),
        ),
        ("group_secret_delete", json!({"id": "nope", "key": "K"})),
        ("group_defaults_set", json!({"id": "nope", "defaults": {}})),
    ] {
        let e = client.call(cmd, args).await.unwrap_err();
        let coded = e
            .chain()
            .find_map(|c| c.downcast_ref::<atlas_core::progress::Coded>())
            .unwrap_or_else(|| panic!("{cmd}: not coded: {e:#}"));
        assert_eq!(coded.code, "crew.group.not_found", "{cmd}");
    }
    // A secret needs a name an environment can hold, and a value.
    for (key, value) in [("1BAD", "v"), ("has space", "v"), ("", "v"), ("OK", "")] {
        client
            .call(
                "group_secret_set",
                json!({"mode": "env", "id": g, "key": key, "value": value}),
            )
            .await
            .expect_err(key);
    }
    assert_eq!(
        client
            .call("group_secrets", json!({"id": g}))
            .await
            .unwrap(),
        json!({"names": [], "secrets": []})
    );
    client.call("shutdown", json!({})).await.ok();
}

// Deleting a group takes its instructions, secrets and defaults with it; none of it comes back for a new group.
#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_group_removes_what_it_carried() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let g = group(&client, "Gone").await;
    client
        .call("group_instructions_set", json!({"id": g, "text": "t"}))
        .await
        .unwrap();
    client
        .call(
            "group_secret_set",
            json!({"mode": "env", "id": g, "key": "K", "value": GROUP_TOKEN}),
        )
        .await
        .unwrap();
    client
        .call(
            "group_defaults_set",
            json!({"id": g, "defaults": {"mode": "ask"}}),
        )
        .await
        .unwrap();
    assert!(dir.join("groups").join(&g).join("secrets.json").exists());
    client.call("group_delete", json!({"id": g})).await.unwrap();
    assert!(!dir.join("groups").join(&g).exists());
    client.call("shutdown", json!({})).await.ok();
}

// The phone: reading names and instructions is `read`, changing anything `act`, also relayed through a Mac.
#[test]
fn group_config_scopes_are_read_for_reading_and_act_for_changing() {
    let scope = |cmd: &str, args: Value| required_scope(&HostCmd::crew_inner(cmd, &args).unwrap());
    for (cmd, args) in [
        ("group_instructions", json!({"id": "g"})),
        ("group_secrets", json!({"id": "g"})),
    ] {
        assert_eq!(scope(cmd, args), Ok(Scope::Read), "{cmd}");
    }
    for (cmd, args) in [
        ("group_instructions_set", json!({"id": "g", "text": "t"})),
        (
            "group_secret_set",
            json!({"mode": "lease", "id": "g", "key": "K", "value": "v"}),
        ),
        ("group_secret_delete", json!({"id": "g", "key": "K"})),
        ("group_defaults_set", json!({"id": "g", "defaults": {}})),
    ] {
        assert_eq!(scope(cmd, args.clone()), Ok(Scope::Act), "{cmd}");
        let relayed = HostCmd::crew_inner(
            "crew_call",
            &json!({"server": "s", "cmd": cmd, "args": args}),
        )
        .unwrap();
        assert_eq!(required_scope(&relayed), Ok(Scope::Act), "{cmd} relayed");
    }
}

// #806 reaches `crewmate_create`: a crewmate made in a group has its project inside the group's repositories, or is not
// made at all (no crewmate, no directory left behind); an allowed project and a folder are accepted.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_created_in_a_group_cannot_start_outside_its_repositories() {
    let _bin = lock_agent_bin().await;
    // An allowed project starts a background checkout: the real git is replaced by one that fails at once.
    *crate::crew::project::TEST_GIT_PROGRAM.lock() = Some("false".into());
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let g = client
        .call(
            "group_create",
            json!({"name": "Bounded", "projects": ["https://github.com/acme/alpha"]}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let create = |name: &str, project: Value| {
        client.call(
            "crewmate_create",
            json!({"name": name, "role": "r", "agent": "claude", "approval": "auto",
                   "group": g, "project": project}),
        )
    };

    let e = create(
        "Outside",
        json!({"kind": "git", "url": "https://github.com/acme/beta.git"}),
    )
    .await
    .unwrap_err();
    let coded = e
        .chain()
        .find_map(|c| c.downcast_ref::<atlas_core::progress::Coded>())
        .unwrap_or_else(|| panic!("not coded: {e:#}"));
    assert_eq!(coded.code, "crew.group.project_outside");
    assert_eq!(coded.args["group"], g.as_str());
    assert_eq!(coded.args["project"], "https://github.com/acme/beta");
    let listed = client.call("crewmate_list", json!({})).await.unwrap();
    assert!(
        listed["crewmates"].as_array().unwrap().is_empty(),
        "a refused create leaves no crewmate: {listed}"
    );
    let crew_dirs = std::fs::read_dir(dir.join("crew"))
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(crew_dirs, 0, "and no directory");

    for (name, project) in [
        (
            "Inside",
            json!({"kind": "git", "url": "https://github.com/acme/alpha"}),
        ),
        ("Folder", json!({"kind": "path", "path": "/tmp"})),
    ] {
        let made = create(name, project).await.unwrap();
        assert_eq!(made["group"], g.as_str(), "{name}");
    }
    *crate::crew::project::TEST_GIT_PROGRAM.lock() = None;
    client.call("shutdown", json!({})).await.ok();
}
