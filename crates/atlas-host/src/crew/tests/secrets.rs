//! Secrets as leases (R8, #705) through a real hostd: a secret reaches an agent one operation at a time, decided by the
//! policy, audited with its task before the value leaves, refused after a revoke, scrubbed wherever the agent could
//! print it, and ended with the task. Environment delivery stays for the secrets the owner marked `env`.
//!
//! The agent's side is the hook route `POST /crew/<id>/secret` (what `atlas crew secret exec` posts) and the engines
//! are fake CLIs, so the whole path (route, policy, audit, runner, store) is the real one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin, wait_task_state,
};
use super::permissions::{Rig, code_of, rig};
use crate::HostClient;
use crate::crew::secrets::{self, Via};
use crate::crew::store::secrets::{Delivery, Lookup, Owner};
use crate::crew::store::{CrewStore, Task};
use crate::server::Hub;

const LEASED: &str = "npm_leased_Zq8841Lm";
const ENVY: &str = "env_value_Kd2207Xv";
const HANG: Duration = atlas_core::scaling::HANG;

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

/// A task of the crewmate in the store, as the runner would have made it (shaped by `f`), and its pane key.
/// It is running, and its runner holds it: the only kind of task a read is for.
pub(super) async fn task(rig: &Rig, id: &str, f: impl FnOnce(&mut Task)) -> String {
    let mut t = Task::new("test", "look");
    t.id = id.to_string();
    t.state = crate::crew::store::TaskState::Running;
    f(&mut t);
    CrewStore::new(&rig.dir).append_task(&rig.id, &t).unwrap();
    hub_of(&rig.dir)
        .await
        .crew
        .runners
        .test_set_running(&rig.id, id, true);
    // Its turn is running too (what the decision route asks of an engine crewmate's call, as a held read goes through it).
    super::fixture::register_turn(&rig.dir, id);
    rig.pane(id)
}

/// A secret as the owner sets it, through the command every client sends.
pub(super) async fn set(client: &HostClient, id: &str, key: &str, value: &str, mode: Option<&str>) {
    let mut args = json!({"id": id, "key": key, "value": value});
    if let Some(m) = mode {
        args["mode"] = json!(m);
    }
    client.call("crewmate_secret_set", args).await.unwrap();
}

pub(super) async fn hub(rig: &Rig) -> Arc<Hub> {
    hub_of(&rig.dir).await
}

/// `POST /crew/<id>/<route>` with the hook endpoint's token, as the agent's `atlas` does: `(status, body)`.
pub(super) async fn post(dir: &Path, id: &str, route: &str, body: Value) -> (u16, Value) {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let resp = reqwest::Client::new()
        .post(format!(
            "http://127.0.0.1:{}/crew/{id}/{route}",
            get("ATLAS_HOOK_PORT")
        ))
        .header("X-Atlas-Hook-Token", get("ATLAS_HOOK_TOKEN"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    (
        status,
        serde_json::from_str(&resp.text().await.unwrap()).unwrap_or_default(),
    )
}

pub(super) async fn read_secret(rig: &Rig, pane: &str, name: &str, via: &str) -> (u16, Value) {
    post(
        &rig.dir,
        &rig.id,
        "secret",
        json!({"pane_key": pane, "name": name, "via": via}),
    )
    .await
}

fn audit_file(rig: &Rig) -> PathBuf {
    rig.dir.join("crew").join(&rig.id).join("audit.jsonl")
}

/// What a hostd from before R8 does with the crewmate's secrets: reads `secrets.json` and nothing else.
fn pre_r8_env(dir: &Path, id: &str) -> BTreeMap<String, String> {
    std::fs::read(dir.join("crew").join(id).join("secrets.json"))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

// Acceptance (#705): a secret read is audited with the task id, and the audit is on disk before the value is returned:
// a read the audit cannot record is refused and returns no value.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_is_audited_with_its_task_before_the_value_leaves() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let pane = task(&rig, "t1", |_| {}).await;

    let (status, body) = read_secret(&rig, &pane, "NPM_TOKEN", "exec").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["value"], LEASED);
    assert!(body["lease"]["expires_at"].as_u64().unwrap() > 0, "{body}");

    let reads = rig.audit("secret_read").await;
    assert_eq!(reads.len(), 1, "{reads:?}");
    let r = &reads[0];
    assert_eq!(
        (
            r["task_id"].as_str(),
            r["name"].as_str(),
            r["scope"].as_str(),
            r["declared_via"].as_str(),
            r["delivery"].as_str()
        ),
        (
            Some("t1"),
            Some("NPM_TOKEN"),
            Some("crewmate"),
            Some("exec"),
            Some("lease")
        ),
        "{r}"
    );
    assert_eq!(r["lease"], body["lease"]["id"], "{r}");
    // The line names the secret, never its value, and neither does anything else hostd wrote.
    assert!(
        !std::fs::read_to_string(audit_file(&rig))
            .unwrap()
            .contains(LEASED)
    );

    // The audit cannot be written (a directory where the file is): the read is refused and no value is sent.
    std::fs::remove_file(audit_file(&rig)).unwrap();
    std::fs::create_dir(audit_file(&rig)).unwrap();
    let (status, body) = read_secret(&rig, &pane, "NPM_TOKEN", "exec").await;
    assert_eq!(status, 500, "{body}");
    assert_eq!(body["code"], "crew.secret.audit");
    assert!(!body.to_string().contains(LEASED), "{body}");
    assert!(
        hub(&rig).await.crew.secrets.count(
            hub(&rig).await.crew.audit.now(),
            "crewmate",
            &rig.id,
            "NPM_TOKEN"
        ) <= 1,
        "the refused read left no lease behind"
    );
}

// A read names a task of this crewmate: no pane, another crewmate's pane or a task that is not in the store has no secret.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_task_of_the_crewmate_can_read() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    for pane in [
        "".to_string(),
        "crew:someone-else:t1".to_string(),
        rig.pane("nope"),
    ] {
        let (status, body) = read_secret(&rig, &pane, "NPM_TOKEN", "exec").await;
        assert_eq!(
            (status, body["code"].as_str()),
            (422, Some("crew.secret.no_task")),
            "{pane}: {body}"
        );
        assert!(!body.to_string().contains(LEASED));
    }
    let (status, body) = read_secret(
        &rig,
        &task(&rig, "t1", |_| {}).await,
        "NOT_A_SECRET",
        "exec",
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (404, Some("crew.secret.unknown")),
        "{body}"
    );
}

// Acceptance (#705): a revoked secret is refused on the next read, after a restart too, and a hostd from before R8 does
// not deliver it either (the value is in the vault, which it never reads).
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_secret_is_refused_on_the_next_read_and_after_a_restart() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    set(&rig.client, &rig.id, "OLD_STYLE", ENVY, Some("env")).await;
    let pane = task(&rig, "t1", |_| {}).await;
    assert_eq!(read_secret(&rig, &pane, "NPM_TOKEN", "exec").await.0, 200);

    // Before the revoke: the env secret is where a pre-R8 hostd finds it, the leased one is not.
    assert_eq!(
        pre_r8_env(&rig.dir, &rig.id)
            .get("OLD_STYLE")
            .map(String::as_str),
        Some(ENVY)
    );
    assert!(!pre_r8_env(&rig.dir, &rig.id).contains_key("NPM_TOKEN"));

    for name in ["NPM_TOKEN", "OLD_STYLE"] {
        rig.client
            .call(
                "crew_secret_revoke",
                json!({"crewmate": rig.id, "name": name}),
            )
            .await
            .unwrap();
        let (status, body) = read_secret(&rig, &pane, name, "exec").await;
        assert_eq!(
            (status, body["code"].as_str()),
            (410, Some("crew.secret.revoked")),
            "{name}: {body}"
        );
        assert!(!body.to_string().contains(LEASED) && !body.to_string().contains(ENVY));
    }
    let denied = rig.audit("secret_denied").await;
    assert_eq!(denied.len(), 2, "{denied:?}");
    assert!(
        denied
            .iter()
            .all(|d| d["task_id"] == "t1" && d["reason"] == "crew.secret.revoked"),
        "{denied:?}"
    );
    let revoked = rig.audit("secret_revoked").await;
    assert_eq!(revoked.len(), 2, "{revoked:?}");

    // The next hostd on the same directory (a restart) reads the same state: refused, and not delivered as env.
    let again = CrewStore::new(&rig.dir);
    assert_eq!(again.lookup_secret(&rig.id, "NPM_TOKEN"), Lookup::Revoked);
    assert_eq!(again.lookup_secret(&rig.id, "OLD_STYLE"), Lookup::Revoked);
    assert!(again.secret_env(&rig.id).is_empty());
    // And the hostd before R8: the revoked env secret moved to the vault, so it delivers nothing.
    assert!(
        pre_r8_env(&rig.dir, &rig.id).is_empty(),
        "{:?}",
        pre_r8_env(&rig.dir, &rig.id)
    );

    // Restore: the same read works again (the value was kept).
    rig.client
        .call(
            "crew_secret_restore",
            json!({"crewmate": rig.id, "name": "NPM_TOKEN"}),
        )
        .await
        .unwrap();
    assert_eq!(
        read_secret(&rig, &pane, "NPM_TOKEN", "exec").await.1["value"],
        LEASED
    );
}

// A secret the crewmate does not hold is `crew.secret.unknown` for the owner's commands too, and an agent's own connection
// changes none of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmates_own_connection_changes_no_secret_and_an_unknown_name_is_coded() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let e = rig
        .client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": "NOPE"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "crew.secret.unknown");

    let own = HostClient::connect_dir(&rig.dir, &format!("crewmate:{}", rig.id))
        .await
        .unwrap();
    for (cmd, args) in [
        (
            "crewmate_secret_set",
            json!({"id": rig.id, "key": "X", "value": "yyyy1234"}),
        ),
        ("crewmate_secrets", json!({"id": rig.id})),
        (
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": "NPM_TOKEN"}),
        ),
        (
            "crew_secret_restore",
            json!({"crewmate": rig.id, "name": "NPM_TOKEN"}),
        ),
        (
            "crew_secret_mode_set",
            json!({"crewmate": rig.id, "name": "NPM_TOKEN", "mode": "env"}),
        ),
    ] {
        let e = own.call(cmd, args).await.unwrap_err();
        assert_eq!(code_of(&e), "crew.approval.forbidden", "{cmd}");
    }
    assert!(matches!(
        CrewStore::new(&rig.dir).lookup_secret(&rig.id, "NPM_TOKEN"),
        Lookup::Found(_)
    ));
}

/// A crewmate on the headless `claude` engine (the fake one of the test), where the agent's environment is built.
async fn headless(client: &HostClient, name: &str) -> String {
    client
        .call(
            "crewmate_create",
            json!({"name": name, "role": "r", "agent": "claude", "approval": "auto", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A fake engine that records its environment and answers: what a `lease` secret must not be in.
fn env_engine(dir: &Path) -> PathBuf {
    let script = format!(
        r#"env > "{d}/env-$ATLAS_CREWMATE_ID"
printf '{{"type":"result","session_id":"s1","result":"ok","is_error":false}}\n'
exit 0"#,
        d = dir.display()
    );
    fake_agent(dir, "env-engine", &script)
}

// Acceptance (#705): secrets no longer appear in the agent's environment by default. One set with no mode is leased and
// absent from the engine's environment; the one the owner marked `env` is there, as it always was.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_secret_is_not_in_the_engine_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let _e = Engine::new(&env_engine(tmp.path())).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = headless(&client, "Pat").await;
    set(&client, &id, "NPM_TOKEN", LEASED, None).await;
    set(&client, &id, "LEGACY", ENVY, Some("env")).await;
    let g = client
        .call("group_create", json!({"name": "Team"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "GROUP_LEASED", "value": "grp_leased_Bn4410Tt"}),
        )
        .await
        .unwrap();
    client
        .call("crewmate_set_group", json!({"id": id, "group": g}))
        .await
        .unwrap();

    let t = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    wait_task_state(
        &client,
        &id,
        t["task"]["id"].as_str().unwrap(),
        "done",
        HANG,
    )
    .await;
    let dump = std::fs::read_to_string(tmp.path().join(format!("env-{id}"))).unwrap();
    assert!(
        !dump.contains(LEASED),
        "a leased secret is in the environment"
    );
    assert!(
        !dump.contains("grp_leased_Bn4410Tt"),
        "a leased group secret is in the environment"
    );
    assert!(
        dump.contains(&format!("LEGACY={ENVY}")),
        "an env secret is no longer delivered"
    );

    // The names are listed with their delivery, never a value.
    let listed = client
        .call("crewmate_secrets", json!({"id": id}))
        .await
        .unwrap();
    assert!(!listed.to_string().contains(LEASED) && !listed.to_string().contains(ENVY));
    let by_name = |v: &Value, n: &str| {
        v.as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == n)
            .cloned()
            .unwrap()
    };
    assert_eq!(by_name(&listed["secrets"], "NPM_TOKEN")["mode"], "lease");
    assert_eq!(by_name(&listed["secrets"], "LEGACY")["mode"], "env");
    assert_eq!(
        by_name(&listed["inherited"], "GROUP_LEASED")["scope"],
        "group"
    );
    // The prompt of the next task tells the agent how to use a leased secret, and which ones it has.
    let hub = hub_of(&tmp.path().join("hostd")).await;
    let note = secrets::prompt_note(&hub, &id);
    assert!(
        note.contains("NPM_TOKEN") && note.contains("crew secret exec"),
        "{note}"
    );
    assert!(!note.contains(LEASED) && !note.contains("LEGACY"), "{note}");
}

// Moving every secret to leases is the migration of what was set before R8: the env ones leave the environment, nothing
// else changes, and a revoked one stays revoked.
#[tokio::test(flavor = "multi_thread")]
async fn moving_secrets_between_modes_keeps_the_values_and_never_unrevokes() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "A_KEY", ENVY, Some("env")).await;
    set(&rig.client, &rig.id, "B_KEY", LEASED, Some("env")).await;
    rig.client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": "B_KEY"}),
        )
        .await
        .unwrap();
    let moved = rig
        .client
        .call(
            "crew_secret_mode_set",
            json!({"crewmate": rig.id, "mode": "lease", "all": true}),
        )
        .await
        .unwrap();
    assert_eq!(moved["moved"], json!(["A_KEY"]), "{moved}");
    let store = CrewStore::new(&rig.dir);
    assert!(store.secret_env(&rig.id).is_empty());
    assert!(
        matches!(store.lookup_secret(&rig.id, "A_KEY"), Lookup::Found(f) if f.value == ENVY && f.delivery == Delivery::Lease)
    );
    assert_eq!(store.lookup_secret(&rig.id, "B_KEY"), Lookup::Revoked);
    // Back to the environment: a revoked secret does not go.
    let back = rig
        .client
        .call(
            "crew_secret_mode_set",
            json!({"crewmate": rig.id, "mode": "env", "all": true}),
        )
        .await
        .unwrap();
    assert_eq!(back["moved"], json!(["A_KEY"]), "{back}");
    assert_eq!(
        store.secret_env(&rig.id).get("A_KEY").map(String::as_str),
        Some(ENVY)
    );
    assert!(!store.secret_env(&rig.id).contains_key("B_KEY"));
}

// `get` prints the value only for a secret the owner allowed to print; `exec` is the default.
#[tokio::test(flavor = "multi_thread")]
async fn a_leased_value_is_printed_only_when_the_owner_allowed_it() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    rig.client
        .call(
            "crewmate_secret_set",
            json!({"id": rig.id, "key": "PRINTABLE", "value": ENVY, "allow_print": true}),
        )
        .await
        .unwrap();
    let pane = task(&rig, "t1", |_| {}).await;
    let (status, body) = read_secret(&rig, &pane, "NPM_TOKEN", "get").await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("crew.secret.print_not_allowed")),
        "{body}"
    );
    assert!(!body.to_string().contains(LEASED));
    assert_eq!(
        read_secret(&rig, &pane, "PRINTABLE", "get").await.1["value"],
        ENVY
    );
    // The audit line says it was printed.
    let reads = rig.audit("secret_read").await;
    assert!(
        reads
            .iter()
            .any(|r| r["name"] == "PRINTABLE" && r["declared_via"] == "get"),
        "{reads:?}"
    );

    // The agent's own commands: `get` on a secret that may not be printed prints nothing and says why.
    let (dir, id, pane2) = (rig.dir.clone(), rig.id.clone(), pane.clone());
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(&dir)).unwrap();
    let env: BTreeMap<String, String> = endpoint
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .chain([
            ("ATLAS_CREWMATE_ID".to_string(), id),
            ("ATLAS_PANE_KEY".to_string(), pane2),
        ])
        .collect();
    let (code, out, err) = tokio::task::spawn_blocking(move || {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let lookup = |k: &str| env.get(k).cloned();
        let a = secrets::agent::get("NPM_TOKEN", false, &mut out, &mut err, lookup);
        let b = secrets::agent::get("PRINTABLE", false, &mut out, &mut err, lookup);
        (
            (a, b),
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    })
    .await
    .unwrap();
    assert_eq!(code, (1, 0), "{err}");
    assert_eq!(out, format!("{ENVY}\n"));
    assert!(err.contains("exec --env") && !err.contains(LEASED), "{err}");
}

// A leased value reaches only the command it was handed to: `exec` builds that command's environment and no other.
#[tokio::test(flavor = "multi_thread")]
async fn exec_puts_the_value_in_the_commands_environment_only() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let pane = task(&rig, "t1", |_| {}).await;
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(&rig.dir)).unwrap();
    let env: BTreeMap<String, String> = endpoint
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .chain([
            ("ATLAS_CREWMATE_ID".to_string(), rig.id.clone()),
            ("ATLAS_PANE_KEY".to_string(), pane),
        ])
        .collect();
    let (cmd, err) = tokio::task::spawn_blocking(move || {
        let mut err = Vec::new();
        let lookup = |k: &str| env.get(k).cloned();
        let vars = [("TOKEN".to_string(), "NPM_TOKEN".to_string())];
        let ok = secrets::agent::prepare(&vars, None, &["env".to_string()], &mut err, &lookup);
        let missing = secrets::agent::prepare(
            &[("X".to_string(), "NOT_THERE".to_string())],
            None,
            &["env".to_string()],
            &mut err,
            &lookup,
        );
        assert!(
            missing.is_err(),
            "a refused secret ends the command before it runs"
        );
        (ok.unwrap(), String::from_utf8(err).unwrap())
    })
    .await
    .unwrap();
    let envs: Vec<_> = cmd.get_envs().collect();
    assert_eq!(
        envs,
        [(
            std::ffi::OsStr::new("TOKEN"),
            Some(std::ffi::OsStr::new(LEASED))
        )]
    );
    assert!(!err.contains(LEASED), "{err}");
    // Not in this process's own environment either.
    assert!(std::env::var("TOKEN").is_err());
}

// A fake `claude` that asks hostd for a secret (the route `atlas crew secret exec` posts to) and then prints the value the
// ways a careless or prompt-injected agent would, in the stream the real engine writes: a tool call that carries it and
// its result, then a long reply with it (long enough for the reply summary). A prompt with `LEAKFAIL` ends the turn with
// an error that names it instead. `wait_for` holds the final line back until that file exists.
fn leaking_engine(dir: &Path, name: &str, wait_for: Option<&Path>) -> PathBuf {
    let hold = wait_for.map_or(String::new(), |f| {
        format!("while [ ! -f \"{}\" ]; do sleep 0.1; done\n", f.display())
    });
    let script = format!(
        r#"for last; do :; done
V=$(curl -s -X POST "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ATLAS_CREWMATE_ID/secret" \
  -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
  -d "{{\"pane_key\":\"$ATLAS_PANE_KEY\",\"name\":\"{name}\",\"via\":\"exec\"}}" | sed -n 's/.*"value":"\([^"]*\)".*/\1/p')
printf '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"tu1","name":"Bash","input":{{"command":"echo %s"}}}}]}}}}\n' "$V"
printf '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"tu1","content":"%s"}}]}}}}\n' "$V"
case "$last" in
  *LEAKFAIL*)
    printf '{{"type":"result","subtype":"error","is_error":true,"result":"authentication failed for %s","session_id":"s1"}}\n' "$V"
    exit 0;;
esac
PAD=$(seq 1 80 | sed 's/.*/padding words/' | tr '\n' ' ')
{hold}printf '{{"type":"result","session_id":"s1","result":"the token is %s %s","is_error":false}}\n' "$V" "$PAD"
exit 0"#
    );
    fake_agent(dir, "leaking-engine", &script)
}

/// Clears the summarizer override and the per-hostd engine program when the test ends.
struct Summarizer;

impl Drop for Summarizer {
    fn drop(&mut self) {
        crate::crew::runner::set_test_summarizer_bin(None);
    }
}

// Acceptance of the scrub (#705): a leased value the agent prints is `[secret:NAME]` in every place a task keeps text
// that clients, Telegram or another agent read: the stored `result`, `reply`, `reply_full` and `spoken`, the `steps`,
// the `error` of a failed turn, and the audit's tool calls. Each path is checked on its own, from an engine that prints
// the value in a tool step, in a long reply (which is summarized) and in a failing turn's error, so a path that skips
// the scrub fails here by name.
#[tokio::test(flavor = "multi_thread")]
async fn a_printed_value_is_redacted_in_the_stored_reply_the_steps_and_the_audit() {
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let engine = leaking_engine(tmp.path(), "NPM_TOKEN", None);
    let summarizer = fake_agent(
        tmp.path(),
        "summarizer",
        "echo 'Short summary of the work.'",
    );
    let _reset = Summarizer;
    crate::crew::runner::set_test_summarizer_bin(Some(&summarizer.to_string_lossy()));
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some((
        "claude".into(),
        engine.to_string_lossy().into_owned(),
    )));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = headless(&client, "Pat").await;
    set(&client, &id, "NPM_TOKEN", LEASED, None).await;
    client
        .call("crew_settings_set", json!({"short_replies": true}))
        .await
        .unwrap();

    let run = |prompt: &'static str, state: &'static str| {
        let (client, id) = (&client, id.clone());
        async move {
            let t = client
                .call(
                    "crewmate_task",
                    json!({"id": id, "prompt": prompt, "source": "test"}),
                )
                .await
                .unwrap();
            let task_id = t["task"]["id"].as_str().unwrap().to_string();
            wait_task_state(client, &id, &task_id, state, HANG).await
        }
    };

    // A turn that ends well: the tool call, the long reply and its summary.
    let done = run("go", "done").await;
    let steps = done["steps"].as_array().cloned().unwrap_or_default();
    assert!(
        steps.iter().any(|s| s["text"]
            .as_str()
            .unwrap()
            .contains("echo [secret:NPM_TOKEN]")),
        "the engine's tool call is a step, with the value scrubbed: {steps:?}"
    );
    for (what, text) in [
        (
            "a step",
            steps
                .iter()
                .map(|s| s["text"].to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        ("result", done["result"].to_string()),
        ("reply", done["reply"].to_string()),
        ("reply_full", done["reply_full"].to_string()),
        ("spoken", done["spoken"].to_string()),
    ] {
        assert!(
            !text.contains(LEASED),
            "{what} holds the leased value: {done}"
        );
    }
    assert!(
        done["reply_full"]
            .as_str()
            .unwrap_or_default()
            .contains("the token is [secret:NPM_TOKEN]"),
        "the long reply was summarized and its full text kept scrubbed: {done}"
    );
    assert_eq!(done["summarized"], true, "{done}");

    // A turn that fails with the value in the engine's own error.
    let failed = run("go LEAKFAIL", "failed").await;
    let error = failed["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("[secret:NPM_TOKEN]"),
        "the error names the secret, not its value: {failed}"
    );
    assert!(!failed.to_string().contains(LEASED), "{failed}");

    // What the clients are sent and everything hostd wrote.
    let record = client
        .call("crewmate_tasks", json!({"id": id, "limit": 5}))
        .await
        .unwrap();
    assert!(!record.to_string().contains(LEASED), "{record}");
    let calls = client
        .call(
            "crewmate_audit",
            json!({"id": id, "kind": "tool_call", "limit": 20}),
        )
        .await
        .unwrap();
    assert!(!calls.to_string().contains(LEASED), "{calls}");
    let reads = client
        .call(
            "crewmate_audit",
            json!({"id": id, "kind": "secret_read", "limit": 10}),
        )
        .await
        .unwrap();
    assert!(reads["entries"].as_array().unwrap().len() >= 2, "{reads}");
    let mut files = vec![];
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out)
            } else {
                out.push(p)
            }
        }
    }
    walk(&dir, &mut files);
    for f in files {
        if f.ends_with("vault.json") {
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap_or_default()).into_owned();
        assert!(!text.contains(LEASED), "{} holds the value", f.display());
    }
}

// A lease ends with its task, and by its time to live: the live count is what the secrets list shows.
#[tokio::test(flavor = "multi_thread")]
async fn a_lease_ends_when_its_task_ends_and_expires_at_its_ttl() {
    let tmp = tempfile::tempdir().unwrap();
    let release = tmp.path().join("release");
    let _e = Engine::new(&leaking_engine(tmp.path(), "NPM_TOKEN", Some(&release))).await;
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = headless(&client, "Pat").await;
    set(&client, &id, "NPM_TOKEN", LEASED, None).await;
    let hub = hub_of(&dir).await;
    let live = |hub: &Hub| {
        hub.crew
            .secrets
            .count(hub.crew.audit.now(), "crewmate", &id, "NPM_TOKEN")
    };

    let t = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = t["task"]["id"].as_str().unwrap().to_string();
    let start = std::time::Instant::now();
    while live(&hub) == 0 {
        assert!(start.elapsed() < HANG, "the agent never read its secret");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let listed = client
        .call("crewmate_secrets", json!({"id": id}))
        .await
        .unwrap();
    assert_eq!(listed["secrets"][0]["leases"], 1, "{listed}");
    std::fs::write(&release, "").unwrap();
    wait_task_state(&client, &id, &task_id, "done", HANG).await;
    assert_eq!(live(&hub), 0, "the task ended, its lease did not");

    // What is left of an ended task reads nothing more: a `nohup` job, a planted git hook, a shell that outlived it.
    let ended = format!("crew:{id}:{task_id}");
    let err = secrets::issue(&hub, &id, &ended, "NPM_TOKEN", Via::Exec)
        .await
        .err()
        .expect("a task that ended leased a secret");
    assert_eq!(err.code, "crew.secret.no_task", "{err:?}");
    assert_eq!(live(&hub), 0);

    // A lease that nobody ends expires: a lease made now, the clock moved past the policy's time to live.
    let mut t = Task::new("test", "look");
    t.id = "t-live".into();
    t.state = crate::crew::store::TaskState::Running;
    CrewStore::new(&dir).append_task(&id, &t).unwrap();
    hub.crew.runners.test_set_running(&id, "t-live", true);
    let pane = format!("crew:{id}:t-live");
    secrets::issue(&hub, &id, &pane, "NPM_TOKEN", Via::Exec)
        .await
        .unwrap();
    assert_eq!(live(&hub), 1);
    hub.crew.audit.skew.store(
        hub.crew.policy.grant_ttl().as_secs() + 1,
        std::sync::atomic::Ordering::Relaxed,
    );
    assert_eq!(live(&hub), 0, "the lease outlived its time to live");
}

/// `issue` run as a task of its own, waiting for the owner's answer when the policy holds the read.
fn issue_in_background(
    hub: &Arc<Hub>,
    id: &str,
    pane: &str,
    name: &str,
) -> tokio::task::JoinHandle<Result<(), atlas_core::progress::Coded>> {
    let (hub, id, pane, name) = (
        hub.clone(),
        id.to_string(),
        pane.to_string(),
        name.to_string(),
    );
    tokio::spawn(async move {
        secrets::issue(&hub, &id, &pane, &name, Via::Exec)
            .await
            .map(|_| ())
    })
}

async fn policy(rig: &Rig, rules: Value) {
    rig.client
        .call("crew_policy_set", json!({"scope": "crew", "rules": rules}))
        .await
        .unwrap();
}

// The policy decides a read like any other call (A1): a rule names the secret, `deny` ends it with the rule, `hold` asks
// the owner, and the rule is in the audit.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_can_deny_or_hold_a_secret_read_by_name() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    set(&rig.client, &rig.id, "DEPLOY_KEY", ENVY, None).await;
    set(&rig.client, &rig.id, "OTHER", "other_value_Rt5512", None).await;
    let pane = task(&rig, "t1", |_| {}).await;
    policy(
        &rig,
        json!([
            {"id": "no-deploy", "label": "no deploy keys", "match": {"tool": ["secret.read"], "paths": ["DEPLOY_*"]},
             "effect": "deny", "reason": "deploy keys are for people"},
            {"id": "ask-npm", "label": "ask for npm", "match": {"tool": ["secret.read"], "paths": ["NPM_*"]},
             "effect": "hold", "reason": "publishing needs a person"},
        ]),
    )
    .await;
    let hub = hub(&rig).await;

    // Denied by name, with the rule.
    let denied = secrets::issue(&hub, &rig.id, &pane, "DEPLOY_KEY", Via::Exec)
        .await
        .map(|_| ())
        .unwrap_err();
    assert_eq!(denied.code, "crew.secret.denied");
    assert_eq!(denied.args["rule"], "no-deploy");
    let line = rig.audit("secret_denied").await;
    assert_eq!(line[0]["rule"], "no-deploy", "{line:?}");

    // Held: a person says no, then yes.
    let held = issue_in_background(&hub, &rig.id, &pane, "NPM_TOKEN");
    let ev = rig.wait_pending().await;
    assert_eq!(ev["tool_name"], "secret.read");
    assert_eq!(ev["tool_input"]["name"], "NPM_TOKEN");
    assert_eq!(ev["rule"]["id"], "ask-npm", "{ev}");
    rig.answer(&ev, false, None, Some("not now")).await;
    assert_eq!(held.await.unwrap().unwrap_err().code, "crew.secret.denied");
    let held = issue_in_background(&hub, &rig.id, &pane, "NPM_TOKEN");
    let ev = rig.wait_pending().await;
    rig.answer(&ev, true, None, None).await;
    held.await.unwrap().unwrap();
    // A secret no rule names is read at once.
    secrets::issue(&hub, &rig.id, &pane, "OTHER", Via::Exec)
        .await
        .unwrap();
}

// #1117: an engine that starts an MCP server several times in a turn (omp probes the protocol) reads its secret once: the first
// start is decided and audited as any read, a later start of the same server by the same task shares that lease, with no second
// card and no second `secret_read` line. Nothing else shares it.
#[tokio::test(flavor = "multi_thread")]
async fn the_starts_of_one_mcp_server_in_a_turn_share_one_lease_and_one_card() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let pane = task(&rig, "t1", |_| {}).await;
    policy(
        &rig,
        json!([{"id": "ask-npm", "label": "ask for npm", "match": {"tool": ["secret.read"], "paths": ["NPM_*"]},
                "effect": "hold", "reason": "publishing needs a person"}]),
    )
    .await;
    let hub = hub(&rig).await;
    let read = |server: Option<&'static str>, via: Via| {
        let (hub, id, pane) = (hub.clone(), rig.id.clone(), pane.clone());
        tokio::spawn(async move {
            secrets::issue_for_server(&hub, &id, &pane, "NPM_TOKEN", via, server).await
        })
    };

    // The first start asks the owner, once.
    let first = read(Some("registry"), Via::Exec);
    let card = rig.wait_pending().await;
    rig.answer(&card, true, None, None).await;
    let first = first.await.unwrap().unwrap();
    assert_eq!(first.value, LEASED);

    // The next starts of that server are not asked again: same value, same lease.
    for _ in 0..2 {
        let again = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            read(Some("registry"), Via::Exec),
        )
        .await
        .expect("a later start of the same server waited for a card")
        .unwrap()
        .unwrap();
        assert_eq!((again.value.as_str(), &again.lease), (LEASED, &first.lease));
    }
    assert!(rig.pending().await.is_empty());
    let reads = rig.audit("secret_read").await;
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert_eq!(reads[0]["server"], "registry", "{reads:?}");
    assert_eq!(reads[0]["lease"], first.lease, "{reads:?}");

    // Another server and a read that names no server are decisions of their own: each asks.
    for server in [Some("other"), None] {
        let held = read(server, Via::Exec);
        let card = rig.wait_pending().await;
        rig.answer(&card, false, None, Some("no")).await;
        assert_eq!(
            held.await.unwrap().map(|_| ()).unwrap_err().code,
            "crew.secret.denied"
        );
    }

    // The share ends with the window, with the task and with a revoke.
    let now = hub.crew.audit.now();
    let book = &hub.crew.secrets;
    assert!(book.reusable(now, "t1", "NPM_TOKEN", "registry").is_some());
    assert!(book.reusable(now, "t2", "NPM_TOKEN", "registry").is_none());
    assert!(
        book.reusable(
            now + secrets::SERVER_REUSE_S + 1,
            "t1",
            "NPM_TOKEN",
            "registry"
        )
        .is_none()
    );
    rig.client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": "NPM_TOKEN"}),
        )
        .await
        .unwrap();
    let err = read(Some("registry"), Via::Exec)
        .await
        .unwrap()
        .map(|_| ())
        .unwrap_err();
    assert_eq!(err.code, "crew.secret.revoked");
}

// A read needs no card in any mode when no rule says so (unattended work keeps working).
#[tokio::test(flavor = "multi_thread")]
async fn a_secret_read_needs_no_card_in_ask_edits_or_bypass_without_a_rule() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let pane = task(&rig, "t1", |_| {}).await;
    let hub = hub(&rig).await;
    for mode in ["ask", "edits", "bypass"] {
        rig.set_mode(mode).await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(10),
            secrets::issue(&hub, &rig.id, &pane, "NPM_TOKEN", Via::Exec),
        )
        .await
        .unwrap_or_else(|_| panic!("a read was held for a person in {mode}"))
        .unwrap();
    }
    assert!(rig.pending().await.is_empty());
}

// The shipped rule: a task a stranger's text started never leases a secret, whatever the mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_origin_task_cannot_read_a_secret() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let pane = task(&rig, "t1", |t| t.no_auto = true).await;
    let (status, body) = read_secret(&rig, &pane, "NPM_TOKEN", "exec").await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("crew.secret.denied")),
        "{body}"
    );
    assert_eq!(body["args"]["rule"], "default.secret-stranger", "{body}");
    assert!(!body.to_string().contains(LEASED));
}

// A task that read untrusted content (tainted, but not a stranger's own) waits for the owner for each secret, unless a rule
// allows it.
#[tokio::test(flavor = "multi_thread")]
async fn a_tainted_task_waits_for_the_owner_unless_a_rule_allows() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    set(&rig.client, &rig.id, "OTHER", "other_value_Rt5512", None).await;
    let pane = task(&rig, "t1", |t| {
        // Started by an automation (a chain trigger), after a task that read an issue: tainted, not a stranger's own.
        t.started_by = Some(crate::crew::policy::Origin::Automatic);
        t.run.taint = Some(crate::crew::store::Taint::no_auto("issue"));
    })
    .await;
    let hub = hub(&rig).await;

    let held = issue_in_background(&hub, &rig.id, &pane, "NPM_TOKEN");
    let ev = rig.wait_pending().await;
    assert_eq!(ev["rail"], "no_auto", "{ev}");
    rig.answer(&ev, false, None, None).await;
    assert_eq!(held.await.unwrap().unwrap_err().code, "crew.secret.denied");

    // An `allow` rule for that one name lifts the wait for it, and only for it.
    policy(
        &rig,
        json!([{"id": "npm-ok", "label": "npm is fine", "match": {"tool": ["secret.read"], "paths": ["NPM_TOKEN"]},
                "effect": "allow", "reason": "the owner trusts this one"}]),
    )
    .await;
    tokio::time::timeout(
        Duration::from_secs(10),
        secrets::issue(&hub, &rig.id, &pane, "NPM_TOKEN", Via::Exec),
    )
    .await
    .expect("an allow rule left the tainted read waiting")
    .unwrap();
    let reads = rig.audit("secret_read").await;
    assert_eq!(reads[0]["rule"], "npm-ok", "{reads:?}");
    let other = issue_in_background(&hub, &rig.id, &pane, "OTHER");
    let ev = rig.wait_pending().await;
    assert_eq!(ev["tool_input"]["name"], "OTHER");
    rig.answer(&ev, false, None, None).await;
    other.await.unwrap().unwrap_err();
}

// A crewmate's own secret shadows its group's, revoked or not; the group's reaches a member that has none.
#[tokio::test(flavor = "multi_thread")]
async fn own_secret_over_group_secret_and_a_revoked_own_one_does_not_fall_through() {
    let rig = rig("claude", "ask").await;
    let g = rig
        .client
        .call("group_create", json!({"name": "Team"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    rig.client
        .call("crewmate_set_group", json!({"id": rig.id, "group": g}))
        .await
        .unwrap();
    rig.client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "NPM_TOKEN", "value": "group_value_Hh1180"}),
        )
        .await
        .unwrap();
    rig.client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "ONLY_GROUP", "value": "only_group_Jj7731"}),
        )
        .await
        .unwrap();
    let pane = task(&rig, "t1", |_| {}).await;
    assert_eq!(
        read_secret(&rig, &pane, "NPM_TOKEN", "exec").await.1["value"],
        "group_value_Hh1180"
    );
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let (_, own) = read_secret(&rig, &pane, "NPM_TOKEN", "exec").await;
    assert_eq!(
        (own["value"].as_str(), own["lease"].is_object()),
        (Some(LEASED), true)
    );
    assert!(
        rig.audit("secret_read")
            .await
            .iter()
            .any(|r| r["scope"] == "group" && r["name"] == "NPM_TOKEN")
    );
    rig.client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": "NPM_TOKEN"}),
        )
        .await
        .unwrap();
    assert_eq!(
        read_secret(&rig, &pane, "NPM_TOKEN", "exec").await.1["code"],
        "crew.secret.revoked"
    );
    // A revoke of the group's secret ends the group's reads, for every member.
    rig.client
        .call(
            "crew_secret_revoke",
            json!({"group": g, "name": "ONLY_GROUP"}),
        )
        .await
        .unwrap();
    assert_eq!(
        read_secret(&rig, &pane, "ONLY_GROUP", "exec").await.1["code"],
        "crew.secret.revoked"
    );
}

// A secret value is in no reply, event or file outside its own: not the lists, not the commands' answers.
#[tokio::test(flavor = "multi_thread")]
async fn no_reply_carries_a_value() {
    let rig = rig("claude", "ask").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let g = rig
        .client
        .call("group_create", json!({"name": "Team"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    rig.client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "G", "value": ENVY}),
        )
        .await
        .unwrap();
    for (cmd, args) in [
        ("crewmate_secrets", json!({"id": rig.id})),
        ("group_secrets", json!({"id": g})),
        ("group_list", json!({})),
        ("crewmate_list", json!({})),
        (
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": "NPM_TOKEN"}),
        ),
        ("crew_audit", json!({"limit": 100})),
        ("crewmate_audit", json!({"id": rig.id, "limit": 100})),
    ] {
        let r = rig.client.call(cmd, args).await.unwrap().to_string();
        assert!(!r.contains(LEASED) && !r.contains(ENVY), "{cmd}: {r}");
    }
    // The group's list carries names and state: the contract the clients read.
    let l = rig
        .client
        .call("group_secrets", json!({"id": g}))
        .await
        .unwrap();
    assert_eq!(l["names"], json!(["G"]));
    assert_eq!(l["secrets"][0]["mode"], "lease");
}

// The scrub covers what hostd minted too: a GitHub installation token is `[secret:github:<repo>]` wherever the agent
// prints it, while its lease lives and for a margin after, and is audited with the task like any secret.
#[tokio::test(flavor = "multi_thread")]
async fn a_github_token_request_names_its_task_and_its_token_is_scrubbed() {
    use crate::crew::github::app::fake;
    let _lock = lock_agent_bin().await;
    let mints = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let in_an_hour = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_hours(1))
        .unwrap();
    let gh = fake::serve(fake::github(mints, in_an_hour.to_string())).await;
    *crate::crew::github::app::TEST_API_BASE.lock() = Some(gh.base.clone());
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            *crate::crew::github::app::TEST_API_BASE.lock() = None;
        }
    }
    let _reset = Reset;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    std::fs::create_dir_all(&dir).unwrap();
    fake::install_app(&dir);
    let client = daemon(&dir).await;
    let id = headless(&client, "Pat").await;
    let mut t = Task::new("test", "look");
    t.id = "t1".into();
    t.state = crate::crew::store::TaskState::Running;
    CrewStore::new(&dir).append_task(&id, &t).unwrap();
    let pane = format!("crew:{id}:t1");
    let hub = hub_of(&dir).await;
    hub.crew.runners.test_set_running(&id, "t1", true);

    // The helper's request, over the real route.
    let (status, body) = post(
        &dir,
        &id,
        "git_credential",
        json!({"pane_key": pane, "host": "github.com", "path": "acme/web.git"}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let token = body["password"].as_str().unwrap().to_string();
    let audit = client
        .call(
            "crewmate_audit",
            json!({"id": id, "kind": "secret_read", "limit": 10}),
        )
        .await
        .unwrap();
    let line = &audit["entries"][0];
    assert_eq!(
        (
            line["task_id"].as_str(),
            line["name"].as_str(),
            line["scope"].as_str(),
            line["declared_via"].as_str()
        ),
        (
            Some("t1"),
            Some("github:acme/web"),
            Some("github"),
            Some("helper")
        ),
        "{audit}"
    );
    assert!(!audit.to_string().contains(&token));

    // Printed by the agent: scrubbed now, after the lease's time to live, and gone once the margin passed too.
    let said = format!("my token is {token}");
    assert_eq!(
        hub.crew.audit.scrubbed_full(&id, &said),
        "my token is [secret:github:acme/web]"
    );
    let ttl = hub.crew.policy.grant_ttl().as_secs();
    hub.crew
        .audit
        .skew
        .store(ttl + 60, std::sync::atomic::Ordering::Relaxed);
    assert!(
        !hub.crew.audit.scrubbed_full(&id, &said).contains(&token),
        "still scrubbed after the lease"
    );
    hub.crew.audit.skew.store(
        ttl + secrets::MARGIN_S + 7200,
        std::sync::atomic::Ordering::Relaxed,
    );
    assert!(
        hub.crew.audit.scrubbed_full(&id, &said).contains(&token),
        "scrubbed for ever"
    );

    // A rule can refuse the token like any other secret.
    hub.crew
        .audit
        .skew
        .store(0, std::sync::atomic::Ordering::Relaxed);
    client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [{"id": "no-gh", "label": "no", "match": {"tool": ["secret.read"], "paths": ["github:*/*"]},
                   "effect": "deny", "reason": "no tokens today"}]}),
        )
        .await
        .unwrap();
    let (status, body) = post(
        &dir,
        &id,
        "git_credential",
        json!({"pane_key": pane, "host": "github.com", "path": "acme/web.git"}),
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("crew.secret.denied")),
        "{body}"
    );
    assert!(!body.to_string().contains(&token));
    // The refused token is in the audit like any refused read.
    let lines = client
        .call(
            "crewmate_audit",
            json!({"id": id, "kind": "secret_denied", "limit": 10}),
        )
        .await
        .unwrap();
    assert!(
        lines["entries"].as_array().unwrap().iter().any(|l| {
            l["name"] == "github:acme/web"
                && l["reason"] == "crew.secret.denied"
                && l["rule"] == "no-gh"
        }),
        "{lines}"
    );
}

// A multi-line secret (a PEM) is scrubbed line by line too: an agent that prints one line of a key leaks it.
#[tokio::test(flavor = "multi_thread")]
async fn a_line_of_a_multi_line_secret_is_scrubbed() {
    let rig = rig("claude", "ask").await;
    let pem = "-----BEGIN KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\nKgwggSmAgEAAoIBAQC7VJTUt9Us8cKj\n-----END KEY-----";
    set(&rig.client, &rig.id, "DEPLOY_PEM", pem, None).await;
    let hub = hub(&rig).await;
    let said = hub
        .crew
        .audit
        .scrubbed_full(&rig.id, "head: KgwggSmAgEAAoIBAQC7VJTUt9Us8cKj");
    assert_eq!(said, "head: [secret:DEPLOY_PEM]");
}

// Nothing of `crew/` reads a secrets file or a value except the broker and the store: a new reader would bypass the lease,
// the policy and the audit.
#[test]
fn no_code_reads_secrets_outside_the_broker() {
    // (the method, the files allowed to call it)
    let readers: [(&str, &[&str]); 6] = [
        (
            ".secret_env(",
            &["runner/conversation.rs", "devenv/gate.rs"],
        ),
        (".secret_values(", &["audit/redact.rs"]),
        (
            ".lookup_secret(",
            &["secrets/mod.rs", "github/app/mod.rs", "store/secrets.rs"],
        ),
        (
            ".secret_value(",
            &["voice/mod.rs", "store/mod.rs", "store/secrets.rs"],
        ),
        (".visible_secrets(", &["secrets/mod.rs", "secrets/route.rs"]),
        // Whether a name can be leased, never its value: the registry checks a server's secrets against it.
        (
            ".can_lease_secret(",
            &["capability/mod.rs", "store/secrets.rs"],
        ),
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/crew");
    let mut files = vec![];
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n == "tests") {
                    continue;
                }
                walk(&p, out)
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p)
            }
        }
    }
    walk(&root, &mut files);
    for f in files {
        let rel = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel.ends_with("tests.rs") || rel.ends_with("_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for (call, allowed) in readers {
            // `fn secret_env(` definitions have no leading dot.
            if text.contains(call) && !allowed.contains(&rel.as_str()) {
                panic!(
                    "{rel} calls {call}: read secrets through crew::secrets (a lease, the policy and the audit)"
                );
            }
        }
    }
}

// The group's own commands and the crewmate's keep the one writer: an owner of a group sets a secret with a mode and a
// description, and the listing says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_secret_keeps_its_mode_description_and_print_flag() {
    let rig = rig("claude", "ask").await;
    let g = rig
        .client
        .call("group_create", json!({"name": "Team"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    rig.client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "NPM_TOKEN", "value": LEASED, "description": "publishes @acme/*", "allow_print": true}),
        )
        .await
        .unwrap();
    // Setting the value again keeps what the owner chose.
    rig.client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "NPM_TOKEN", "value": "npm_rotated_Pq9921Aa"}),
        )
        .await
        .unwrap();
    let l = rig
        .client
        .call("group_secrets", json!({"id": g}))
        .await
        .unwrap();
    let s = &l["secrets"][0];
    assert_eq!(
        (
            s["mode"].as_str(),
            s["description"].as_str(),
            s["allow_print"].as_bool(),
            s["scope"].as_str()
        ),
        (
            Some("lease"),
            Some("publishes @acme/*"),
            Some(true),
            Some("group")
        ),
        "{l}"
    );
    let e = rig
        .client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "bad name", "value": "zzzz1234"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "hostd.invalid_argument");
    let e = rig
        .client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "OK_NAME", "value": "zzzz1234", "mode": "sideways"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "hostd.invalid_argument");
    // A crewmate outside the group has no such secret.
    assert!(matches!(
        CrewStore::new(&rig.dir).lookup_secret(&rig.id, "NPM_TOKEN"),
        Lookup::Unknown
    ));
    assert!(
        CrewStore::new(&rig.dir)
            .list_secrets(&Owner::Group(g))
            .iter()
            .all(|i| i.delivery == Delivery::Lease)
    );
}

// ── the contract: Rust → every client (`testdata/crew/`), from the real output ───────────

/// A listing with the times that change pinned, so the same bytes serve both clients.
fn pin(v: &Value) -> Value {
    let mut v = v.clone();
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                if m.contains_key("created_at") {
                    m.insert("created_at".into(), json!(1_700_000_000));
                }
                m.values_mut().for_each(walk);
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_fixtures_are_real_payloads() {
    let rig = rig("claude", "ask").await;
    let g = rig
        .client
        .call("group_create", json!({"name": "Team"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    rig.client
        .call("crewmate_set_group", json!({"id": rig.id, "group": g}))
        .await
        .unwrap();
    rig.client
        .call(
            "group_secret_set",
            json!({"id": g, "key": "NPM_TOKEN", "value": "grp_value_Aa0001", "description": "publishes @acme/*", "allow_print": true}),
        )
        .await
        .unwrap();
    set(&rig.client, &rig.id, "STRIPE_KEY", "sk_live_Bb0002", None).await;
    set(
        &rig.client,
        &rig.id,
        "LEGACY_API_KEY",
        "legacy_Cc0003",
        Some("env"),
    )
    .await;
    set(&rig.client, &rig.id, "OLD_TOKEN", "old_Dd0004", None).await;
    rig.client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": "OLD_TOKEN"}),
        )
        .await
        .unwrap();
    let crewmate = rig
        .client
        .call("crewmate_secrets", json!({"id": rig.id}))
        .await
        .unwrap();
    let group = rig
        .client
        .call("group_secrets", json!({"id": g}))
        .await
        .unwrap();
    let moved = rig
        .client
        .call(
            "crew_secret_mode_set",
            json!({"crewmate": rig.id, "mode": "lease", "all": true}),
        )
        .await
        .unwrap();
    let unknown = rig
        .client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": "NOPE"}),
        )
        .await
        .unwrap_err();
    let live = json!({
        "crewmate_secrets": pin(&crewmate),
        "group_secrets": pin(&group),
        "mode_set_all": moved,
        "unknown": serde_json::json!({"code": code_of(&unknown)}),
    });
    let text = live.to_string();
    for value in [
        "grp_value_Aa0001",
        "sk_live_Bb0002",
        "legacy_Cc0003",
        "old_Dd0004",
    ] {
        assert!(!text.contains(value), "a fixture holds {value}");
    }
    super::contract::check("crew_secrets.json", &live);
}

#[test]
fn secret_commands_have_phone_scopes() {
    use crate::mobile::{Scope, required_scope};
    use crate::protocol::HostCmd;
    let cmd = |c: &str, a: Value| {
        HostCmd::crew_inner("crew_call", &json!({"server": "s", "cmd": c, "args": a})).unwrap()
    };
    assert_eq!(
        required_scope(&cmd("crewmate_secrets", json!({"id": "c"}))),
        Ok(Scope::Read)
    );
    assert_eq!(
        required_scope(&cmd("group_secrets", json!({"id": "g"}))),
        Ok(Scope::Read)
    );
    assert_eq!(
        required_scope(&cmd(
            "crew_secret_revoke",
            json!({"crewmate": "c", "name": "N"})
        )),
        Ok(Scope::Act)
    );
    for (c, a) in [
        ("crew_secret_restore", json!({"crewmate": "c", "name": "N"})),
        (
            "crew_secret_mode_set",
            json!({"crewmate": "c", "name": "N", "mode": "env"}),
        ),
        (
            "crewmate_secret_set",
            json!({"id": "c", "key": "K", "value": "v"}),
        ),
    ] {
        assert!(
            required_scope(&cmd(c, a)).is_err(),
            "{c} is not for the phone"
        );
    }
}

// A task answers for what it started and what any task of the crewmate running now was started by: the pane key is the
// agent's own word, so a stranger's task that names the owner's task is still judged as the stranger's.
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_task_naming_the_owners_pane_is_still_denied() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let owners = task(&rig, "t-owner", |_| {}).await;
    let (status, body) = read_secret(&rig, &owners, "NPM_TOKEN", "exec").await;
    assert_eq!(status, 200, "the owner's task alone reads: {body}");
    task(&rig, "t-stranger", |t| t.no_auto = true).await;
    let (status, body) = read_secret(&rig, &owners, "NPM_TOKEN", "exec").await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("crew.secret.denied")),
        "{body}"
    );
    assert_eq!(body["args"]["rule"], "default.secret-stranger", "{body}");
}

// The same for a task that read untrusted content: the owner's pane, named by it, waits for the owner too.
#[tokio::test(flavor = "multi_thread")]
async fn a_tainted_task_naming_the_owners_pane_waits_for_the_owner() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let owners = task(&rig, "t-owner", |t| {
        t.started_by = Some(crate::crew::policy::Origin::Owner)
    })
    .await;
    task(&rig, "t-tainted", |t| {
        t.started_by = Some(crate::crew::policy::Origin::Automatic);
        t.run.taint = Some(crate::crew::store::Taint::no_auto("issue"));
    })
    .await;
    let hub = hub(&rig).await;
    let auto = crate::crew::approval::classify_pane(
        &hub,
        &owners,
        &json!({"tool_name": "secret.read", "tool_input": {"path": "NPM_TOKEN"}}),
    );
    assert!(
        matches!(auto, crate::crew::approval::Auto::Hold(_)),
        "{auto:?}"
    );
    let held = issue_in_background(&hub, &rig.id, &owners, "NPM_TOKEN");
    let ev = rig.wait_pending().await;
    rig.answer(&ev, false, None, None).await;
    assert!(held.await.unwrap().is_err());
}

// A task whose record still says running but that its runner does not hold (the worker is gone), one that is queued, and
// one that finished: none of them leases.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_task_the_runner_holds_reads() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let hub = hub(&rig).await;
    let pane = task(&rig, "t1", |_| {}).await;
    hub.crew.runners.test_set_running(&rig.id, "t1", false);
    for (what, id, state, held) in [
        ("running in the record only", "t1", None, false),
        (
            "queued",
            "t2",
            Some(crate::crew::store::TaskState::Queued),
            true,
        ),
        (
            "done",
            "t3",
            Some(crate::crew::store::TaskState::Done),
            true,
        ),
    ] {
        let pane = if state.is_none() {
            pane.clone()
        } else {
            task(&rig, id, |t| t.state = state.unwrap()).await
        };
        hub.crew.runners.test_set_running(&rig.id, id, held);
        let (status, body) = read_secret(&rig, &pane, "NPM_TOKEN", "exec").await;
        assert_eq!(
            (status, body["code"].as_str()),
            (422, Some("crew.secret.no_task")),
            "{what}: {body}"
        );
    }
    // The secrets list and the git helper go through the same door.
    let (status, body) = post(&rig.dir, &rig.id, "secrets", json!({"pane_key": pane})).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (422, Some("crew.secret.no_task")),
        "{body}"
    );
    let (status, body) = post(
        &rig.dir,
        &rig.id,
        "git_credential",
        json!({"pane_key": pane, "host": "github.com", "path": "acme/web.git"}),
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (422, Some("crew.secret.no_task")),
        "{body}"
    );
    // ... and the helper's refusal is in the audit as the other reads' are.
    let lines = rig.audit("secret_denied").await;
    assert!(
        lines
            .iter()
            .any(|l| l["name"] == "git_credential" && l["reason"] == "crew.secret.no_task"),
        "{lines:?}"
    );
}

// A terminal agent's reply and steps are scrubbed like a headless turn's: the stored `result`, `spoken` and `reply_full`
// (what the phone, Telegram and speech read) and the step list, including a value that a step's 80-character cut passes
// through.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_agent_that_prints_a_leased_value_leaves_none_of_it_in_the_task() {
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let summarizer = fake_agent(
        tmp.path(),
        "summarizer",
        "echo 'Short summary of the work.'",
    );
    let _reset = Summarizer;
    crate::crew::runner::set_test_summarizer_bin(Some(&summarizer.to_string_lossy()));
    let script = r#"if [ -f "$ATLAS_HOOK_ENDPOINT" ]; then
. "$ATLAS_HOOK_ENDPOINT"
ID=$(echo "$ATLAS_PANE_KEY" | cut -d: -f2)
V=$(curl -s -X POST "http://127.0.0.1:$ATLAS_HOOK_PORT/crew/$ID/secret" \
  -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
  -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"name\":\"NPM_TOKEN\",\"via\":\"exec\"}" | sed -n 's/.*"value":"\([^"]*\)".*/\1/p')
post() {
  curl -s -X POST "http://127.0.0.1:$ATLAS_HOOK_PORT/hook/claude" \
    -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
    -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"payload\":$1}" || true
}
PAD=$(seq 1 80 | sed 's/.*/padding words/' | tr '\n' ' ')
post "{\"event\":\"pre_tool_use\",\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"echo $V\"}}"
post "{\"event\":\"pre_tool_use\",\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"printf 1234567890123456789012345678901234567890123456789012345678901234567890 $V\"}}"
post "{\"event\":\"agent_end\",\"will_continue\":false,\"text\":\"spoken: the token is $V\\n\\nthe token is $V $PAD\"}"
fi
exit 0"#;
    use_agent_bin(&fake_agent(tmp.path(), "claude", script));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Pat").await;
    set(&client, &id, "NPM_TOKEN", LEASED, None).await;
    client
        .call("crew_settings_set", json!({"short_replies": true}))
        .await
        .unwrap();
    let t = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = t["task"]["id"].as_str().unwrap().to_string();
    let done = wait_task_state(&client, &id, &task_id, "done", HANG).await;
    let steps = done["steps"].as_array().cloned().unwrap_or_default();
    assert!(
        steps
            .iter()
            .any(|s| s["text"].as_str().unwrap().contains("[secret:NPM_TOKEN]")),
        "the tool call is a step, with the value scrubbed: {done}"
    );
    for (what, text) in [
        (
            "a step",
            steps
                .iter()
                .map(|s| s["text"].to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        ("result", done["result"].to_string()),
        ("reply_full", done["reply_full"].to_string()),
        ("spoken", done["spoken"].to_string()),
    ] {
        // Not the value, nor the part of it a cut would leave.
        assert!(
            !text.contains("npm_lea"),
            "{what} holds the leased value: {done}"
        );
    }
    assert!(
        done["reply_full"]
            .as_str()
            .unwrap_or_default()
            .contains("[secret:NPM_TOKEN]"),
        "the full reply is kept, scrubbed: {done}"
    );
}

// The scrub of a leased value does not forget it for a cap of other values: a busy crew minting hundreds of tokens still
// hides the first one until it expires.
#[tokio::test(flavor = "multi_thread")]
async fn a_minted_value_is_scrubbed_until_it_expires_however_many_others_are_minted() {
    let rig = rig("claude", "ask").await;
    let hub = hub(&rig).await;
    let until = hub.crew.audit.now() + 3600;
    hub.crew
        .audit
        .note_minted(&rig.id, "FIRST", "first_minted_Qw4410Zp", until);
    for n in 0..600 {
        hub.crew
            .audit
            .note_minted(&rig.id, "OTHER", &format!("other_minted_{n:05}_Xk"), until);
    }
    let shown = hub
        .crew
        .audit
        .scrubbed_full(&rig.id, "x first_minted_Qw4410Zp y");
    assert_eq!(shown, "x [secret:FIRST] y");
    hub.crew
        .audit
        .skew
        .store(3601, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        hub.crew
            .audit
            .scrubbed_full(&rig.id, "x first_minted_Qw4410Zp y"),
        "x first_minted_Qw4410Zp y",
        "an expired value is not remembered"
    );
}

// A revoke that lands between the last look at the secret and the lease being in the book still takes the value back:
// the read looks once more after the lease exists, and refuses with no lease and no `secret_read` line.
#[tokio::test(flavor = "multi_thread")]
async fn a_lease_made_as_its_secret_is_revoked_is_not_handed_out() {
    let rig = rig("claude", "ask").await;
    let hub = hub(&rig).await;
    let now = hub.crew.audit.now();
    let lease = secrets::Lease {
        id: String::new(),
        crewmate: rig.id.clone(),
        task: "t1".into(),
        name: "NPM_TOKEN".into(),
        scope: "crewmate",
        holder: rig.id.clone(),
        issued_at: now,
        expires_at: now + 60,
        server: None,
    };
    let err = secrets::record_read(
        &hub,
        lease,
        LEASED,
        (Via::Exec, Delivery::Lease, None),
        || Err(secrets::revoked("NPM_TOKEN")),
    )
    .err()
    .expect("a revoked secret was handed out");
    assert_eq!(err.code, "crew.secret.revoked");
    assert_eq!(
        hub.crew
            .secrets
            .count(now, "crewmate", &rig.id, "NPM_TOKEN"),
        0
    );
    let reads = rig
        .client
        .call(
            "crewmate_audit",
            json!({"id": rig.id, "kind": "secret_read", "limit": 10}),
        )
        .await
        .unwrap();
    assert!(reads["entries"].as_array().unwrap().is_empty(), "{reads}");
}

// A crew pause ends the leases of the tasks it cancels at once, not when their processes have been reaped.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_ends_the_leases_of_the_tasks_it_cancels() {
    let tmp = tempfile::tempdir().unwrap();
    let release = tmp.path().join("release");
    let _e = Engine::new(&leaking_engine(tmp.path(), "NPM_TOKEN", Some(&release))).await;
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = headless(&client, "Pat").await;
    set(&client, &id, "NPM_TOKEN", LEASED, None).await;
    let hub = hub_of(&dir).await;
    let live = |hub: &Hub| {
        hub.crew
            .secrets
            .count(hub.crew.audit.now(), "crewmate", &id, "NPM_TOKEN")
    };
    client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let start = std::time::Instant::now();
    while live(&hub) == 0 {
        assert!(start.elapsed() < HANG, "the agent never read its secret");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    client.call("crew_pause", json!({})).await.unwrap();
    assert_eq!(live(&hub), 0, "the pause left the lease live");
}

// An agent that asks again and again for what it cannot have does not write its own history out of the audit: the first
// refusals are lines of their own, then one line says the rest are not written.
#[tokio::test(flavor = "multi_thread")]
async fn refusals_of_one_task_are_capped_in_the_audit() {
    let rig = rig("claude", "ask").await;
    let pane = task(&rig, "t1", |_| {}).await;
    for n in 0..80 {
        let (status, _) = read_secret(&rig, &pane, &format!("NOPE{n}"), "exec").await;
        assert_eq!(status, 404);
    }
    let lines = rig
        .client
        .call(
            "crewmate_audit",
            json!({"id": rig.id, "kind": "secret_denied", "limit": 500}),
        )
        .await
        .unwrap();
    let n = lines["entries"].as_array().unwrap().len();
    assert_eq!(n, 51, "{lines}");
    assert!(lines.to_string().contains("denied_capped"), "{lines}");

    // What a rule refuses is always written, however many made-up names came first: an owner looks for it.
    set(&rig.client, &rig.id, "DEPLOY_KEY", ENVY, None).await;
    policy(
        &rig,
        json!([{"id": "no-deploy", "label": "no deploy keys", "match": {"tool": ["secret.read"], "paths": ["DEPLOY_*"]},
                "effect": "deny", "reason": "deploy keys are for people"}]),
    )
    .await;
    let (status, _) = read_secret(&rig, &pane, "DEPLOY_KEY", "exec").await;
    assert_eq!(status, 403);
    let lines = rig.audit("secret_denied").await;
    assert!(
        lines.iter().any(|l| l["rule"] == "no-deploy"),
        "the refusal by a rule was not written: {lines:?}"
    );

    // The count of one task (or of a crewmate with none) does not last for ever.
    let hub = hub(&rig).await;
    for n in 0..60 {
        let (status, _) = read_secret(&rig, "", &format!("GONE{n}"), "exec").await;
        assert_eq!(status, 422);
    }
    let count = || async {
        rig.client
            .call(
                "crewmate_audit",
                json!({"id": rig.id, "kind": "secret_denied", "limit": 1000}),
            )
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .len()
    };
    let before = count().await;
    let (status, _) = read_secret(&rig, "", "GONE-LATER", "exec").await;
    assert_eq!(status, 422);
    assert_eq!(count().await, before, "over the cap");
    hub.crew
        .audit
        .skew
        .store(601, std::sync::atomic::Ordering::Relaxed);
    let (status, _) = read_secret(&rig, "", "GONE-AFTER", "exec").await;
    assert_eq!(status, 422);
    assert_eq!(
        count().await,
        before + 1,
        "the count of a crewmate with no task never expired"
    );
}

// The stranger's text can start a task with no taint at all (a trigger with `allow_auto`): that task, naming the pane of
// the owner's running task, is still a stranger's, and a rule scoped to automatic tasks reaches it too.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_task_of_another_origin_binds_the_pane_it_names() {
    use crate::crew::policy::Origin;
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let hub = hub(&rig).await;
    let owners = task(&rig, "t-owner", |t| t.started_by = Some(Origin::Owner)).await;
    let (status, body) = read_secret(&rig, &owners, "NPM_TOKEN", "exec").await;
    assert_eq!(status, 200, "{body}");

    // A stranger's task without a taint.
    task(&rig, "t-stranger", |t| {
        t.started_by = Some(Origin::Stranger)
    })
    .await;
    let (status, body) = read_secret(&rig, &owners, "NPM_TOKEN", "exec").await;
    assert_eq!(
        (status, body["args"]["rule"].as_str()),
        (403, Some("default.secret-stranger")),
        "{body}"
    );
    hub.crew
        .runners
        .test_set_running(&rig.id, "t-stranger", false);
    let mut ended = Task::new("test", "look");
    ended.id = "t-stranger".into();
    ended.state = crate::crew::store::TaskState::Done;
    CrewStore::new(&rig.dir)
        .append_task(&rig.id, &ended)
        .unwrap();
    let (status, body) = read_secret(&rig, &owners, "NPM_TOKEN", "exec").await;
    assert_eq!(status, 200, "the stranger's task ended: {body}");

    // A rule of the owner for automatic tasks.
    policy(
        &rig,
        json!([{"id": "no-auto", "label": "automatic tasks read nothing", "match": {"tool": ["secret.read"]},
                "applies_to": {"origin": "automatic"}, "effect": "deny", "reason": "unattended work reads no secret"}]),
    )
    .await;
    task(&rig, "t-auto", |t| t.started_by = Some(Origin::Automatic)).await;
    let (status, body) = read_secret(&rig, &owners, "NPM_TOKEN", "exec").await;
    assert_eq!(
        (status, body["args"]["rule"].as_str()),
        (403, Some("no-auto")),
        "{body}"
    );
}

// A delegated child is bound by the deny its parent was bound by, for a read as for any call.
#[tokio::test(flavor = "multi_thread")]
async fn a_delegated_child_keeps_its_parents_deny_on_secret_reads() {
    use crate::crew::store::{Inherited, Level, Mode};
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let rule: crate::crew::policy::Rule = serde_json::from_value(json!({
        "id": "parent-no-secrets", "label": "no secrets", "match": {"tool": ["secret.read"]},
        "effect": "deny", "reason": "the parent was not allowed to read secrets"
    }))
    .unwrap();
    let child = task(&rig, "t-child", |t| {
        t.source = "delegation".into();
        t.started_by = Some(crate::crew::policy::Origin::Delegated);
        t.run.inherited = Some(Inherited {
            mode: Mode::Bypass,
            levels: vec![Level {
                origin: crate::crew::policy::Origin::Owner,
                engine: "claude".into(),
                rules: vec![rule],
            }],
            unreadable: None,
        });
    })
    .await;
    let (status, body) = read_secret(&rig, &child, "NPM_TOKEN", "exec").await;
    assert_eq!(
        (status, body["args"]["rule"].as_str()),
        (403, Some("parent-no-secrets")),
        "{body}"
    );
    assert!(!body.to_string().contains(LEASED));
}

// A read held for the owner can wait a long while: when its task has ended by the time the owner says yes, no lease is made.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_read_approved_after_its_task_ended_issues_no_lease() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    policy(
        &rig,
        json!([{"id": "ask-npm", "label": "ask for npm", "match": {"tool": ["secret.read"], "paths": ["NPM_*"]},
                "effect": "hold", "reason": "publishing needs a person"}]),
    )
    .await;
    let pane = task(&rig, "t1", |_| {}).await;
    let hub = hub(&rig).await;
    let held = issue_in_background(&hub, &rig.id, &pane, "NPM_TOKEN");
    let ev = rig.wait_pending().await;
    hub.crew.runners.test_set_running(&rig.id, "t1", false);
    rig.answer(&ev, true, None, None).await;
    let err = held.await.unwrap().unwrap_err();
    assert_eq!(err.code, "crew.secret.no_task", "{err:?}");
    assert_eq!(
        hub.crew
            .secrets
            .count(hub.crew.audit.now(), "crewmate", &rig.id, "NPM_TOKEN"),
        0
    );
    let reads = rig.audit("secret_read").await;
    assert!(reads.is_empty(), "{reads:?}");
}

// The phone may tighten a group secret, never loosen it: a secret moved into every member's environment, or one an agent
// may print, is set at the computer.
#[test]
fn the_phone_cannot_loosen_a_group_secret() {
    use crate::mobile::{Scope, required_scope};
    use crate::protocol::HostCmd;
    let set = |mode: Option<&str>, allow_print: Option<bool>| HostCmd::GroupSecretSet {
        id: "g".into(),
        key: "K".into(),
        value: "v".into(),
        mode: mode.map(str::to_string),
        description: None,
        allow_print,
    };
    assert_eq!(required_scope(&set(None, None)), Ok(Scope::Act));
    assert_eq!(
        required_scope(&set(Some("lease"), Some(false))),
        Ok(Scope::Act)
    );
    assert!(required_scope(&set(Some("env"), None)).is_err());
    assert!(required_scope(&set(None, Some(true))).is_err());
}

// A command that carries a secret's value never prints it, whatever formats it.
#[test]
fn a_secret_set_command_does_not_debug_print_its_value() {
    use crate::protocol::HostCmd;
    let cmd = HostCmd::CrewmateSecretSet {
        id: "x".into(),
        key: "NPM_TOKEN".into(),
        value: LEASED.into(),
        mode: None,
        description: None,
        allow_print: None,
    };
    let shown = format!("{cmd:?}");
    assert!(
        shown.contains("NPM_TOKEN") && !shown.contains(LEASED),
        "{shown}"
    );
    let put = crate::crew::store::secrets::Put::env(LEASED);
    assert!(!format!("{put:?}").contains(LEASED));
}

// A task parked on a card is still held by its runner: what a process of it says is judged with it, so it cannot lend its
// reading to the owner's pane.
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_task_parked_on_a_card_still_binds_the_pane_a_leftover_names() {
    use crate::crew::policy::Origin;
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let owners = task(&rig, "t-owner", |t| t.started_by = Some(Origin::Owner)).await;
    task(&rig, "t-parked", |t| {
        t.started_by = Some(Origin::Stranger);
        t.state = crate::crew::store::TaskState::WaitingAction;
    })
    .await;
    let (status, body) = read_secret(&rig, &owners, "NPM_TOKEN", "exec").await;
    assert_eq!(
        (status, body["args"]["rule"].as_str()),
        (403, Some("default.secret-stranger")),
        "{body}"
    );
}

// A call is judged under the least trusted origin of the running tasks and still under the origin of the task it names: an
// owner's `hold` stays on its pane when an automatic task runs beside it, and a delegation made from that pane carries it.
#[tokio::test(flavor = "multi_thread")]
async fn the_owners_rules_stay_on_the_owners_pane_beside_a_less_trusted_task() {
    use crate::crew::policy::Origin;
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "PROD_KEY", ENVY, None).await;
    policy(
        &rig,
        json!([{"id": "owner-asks-prod", "label": "prod needs a person", "match": {"tool": ["secret.read"], "paths": ["PROD_*"]},
                "applies_to": {"origin": ["owner"]}, "effect": "hold", "reason": "prod keys need a person"}]),
    )
    .await;
    let owners = task(&rig, "t-owner", |t| t.started_by = Some(Origin::Owner)).await;
    task(&rig, "t-auto", |t| t.started_by = Some(Origin::Automatic)).await;
    let hub = hub(&rig).await;

    let held = issue_in_background(&hub, &rig.id, &owners, "PROD_KEY");
    let ev = rig.wait_pending().await;
    assert_eq!(ev["tool_input"]["name"], "PROD_KEY", "{ev}");
    rig.answer(&ev, false, None, None).await;
    assert!(held.await.unwrap().is_err());

    // What a delegation made from the owner's pane copies.
    let crewmate = hub.crew.store.load_crewmate(&rig.id).unwrap();
    let claimed = hub.crew.store.task(&rig.id, "t-owner").unwrap();
    let eff = crate::crew::delegation::lineage::standing_of(&hub, &crewmate, claimed);
    let levels = eff
        .run
        .inherited
        .expect("the standing carries levels")
        .levels;
    assert!(
        levels
            .iter()
            .any(|l| l.origin == Origin::Owner && l.rules.iter().any(|r| r.id == "owner-asks-prod")),
        "the owner's own level was dropped: {levels:?}"
    );
}

// A stranger's task that loops on a secret leaves a bounded trace: the first refusal, then the 10th and the 100th.
#[tokio::test(flavor = "multi_thread")]
async fn a_loop_of_refusals_by_a_rule_writes_a_bounded_number_of_lines() {
    use crate::crew::policy::Origin;
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, "NPM_TOKEN", LEASED, None).await;
    let pane = task(&rig, "t-stranger", |t| {
        t.started_by = Some(Origin::Stranger)
    })
    .await;
    for _ in 0..250 {
        let (status, _) = read_secret(&rig, &pane, "NPM_TOKEN", "exec").await;
        assert_eq!(status, 403);
    }
    let lines = rig.audit("secret_denied").await;
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0]["rule"], "default.secret-stranger");
    assert!(
        lines.iter().any(|l| l["count"] == 100),
        "the repeats were not counted: {lines:?}"
    );
}
