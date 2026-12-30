//! Project profiles (#686), through a real hostd: the policy a repository's crewmates get when the owner assigns it
//! (calls cross the real MCP `approve` tool of claude, the owner's commands go in as the clients send them), the
//! `.atlas/crew.yaml` a task reads when it starts, the toolchain it needs before the agent's first turn, and the
//! evidence of a task that changes the file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, daemon, daemon_with, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state,
};
use super::guards::{crewmate_on, project, send, task_of};
use crate::HostClient;
use crate::crew::project::TEST_GIT_PROGRAM;
use crate::crew::spawn::testing::rig;
use crate::crew::store::{CrewStore, Task};

const HANG: Duration = atlas_core::scaling::HANG;

/// A hostd on a temp dir.
struct Hostd {
    tmp: tempfile::TempDir,
    dir: PathBuf,
    client: HostClient,
}

async fn hostd() -> Hostd {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    Hostd { tmp, dir, client }
}

impl Hostd {
    /// A crewmate on a Git remote whose checkout never reaches the network (`git` is `false`).
    async fn on_remote(&self, url: &str, mode: &str) -> String {
        *TEST_GIT_PROGRAM.lock() = Some("false".into());
        // The host's own `gh` login must not decide whether a task of a GitHub project starts.
        crate::crew::runner::TEST_GITHUB_LOGGED_IN.set(Some(true));
        let v = self
            .client
            .call(
                "crewmate_create",
                json!({"name": "Remote", "role": "r", "agent": "claude", "approval": mode,
                       "project": {"kind": "git", "url": url}}),
            )
            .await
            .unwrap();
        v["id"].as_str().unwrap().to_string()
    }

    /// What claude's `mcp__atlas__approve` tool says for this call of `task`.
    fn approve(&self, id: &str, task: &str, input: Value) -> tokio::task::JoinHandle<Value> {
        let (dir, id, pane) = (
            self.dir.clone(),
            id.to_string(),
            format!("crew:{id}:{task}"),
        );
        let args = json!({"tool_name": "Bash", "tool_input": input});
        tokio::spawn(async move {
            let r = crate::crew::mcp::call_for_test(&dir, &id, &pane, "approve", args)
                .await
                .unwrap();
            serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
        })
    }

    /// The call is decided at once: allowed, or denied with the rule's reason.
    async fn run(&self, id: &str, task: &str, command: &str) -> Value {
        tokio::time::timeout(HANG, self.approve(id, task, json!({"command": command})))
            .await
            .unwrap_or_else(|_| panic!("{command:?} was held for a person"))
            .unwrap()
    }

    async fn audit(&self, id: Option<&str>, kind: &str) -> Vec<Value> {
        let (cmd, args) = match id {
            Some(id) => (
                "crewmate_audit",
                json!({"id": id, "kind": kind, "limit": 200}),
            ),
            None => ("crew_audit", json!({"kind": kind, "limit": 200})),
        };
        self.client.call(cmd, args).await.unwrap()["entries"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn project_rules(&self, key: &str) -> Vec<String> {
        let v = self
            .client
            .call("crew_policy_get", json!({"scope": "project", "id": key}))
            .await
            .unwrap();
        v["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    }
}

impl Drop for Hostd {
    fn drop(&mut self) {
        *TEST_GIT_PROGRAM.lock() = None;
        crate::crew::runner::TEST_GITHUB_LOGGED_IN.set(None);
        let _ = &self.tmp;
    }
}

/// Make a task of `id` the way an automatic trigger or the owner would, without running it.
fn store_task(dir: &Path, id: &str, task: &str, started_by: Option<&str>) {
    let mut v = serde_json::to_value(Task::new("test", "do it")).unwrap();
    v["id"] = json!(task);
    if let Some(origin) = started_by {
        v["started_by"] = json!(origin);
    }
    let task: Task = serde_json::from_value(v).unwrap();
    CrewStore::new(dir).append_task(id, &task).unwrap();
}

fn write_profile(root: &Path, text: &str) {
    let path = root.join(".atlas/crew.yaml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn denied_by(reply: &Value) -> Option<String> {
    (reply["behavior"] == "deny").then(|| reply["message"].as_str().unwrap_or_default().to_string())
}

// ── authority: the template a repository's crewmates get ─────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_assigned_to_ac_cannot_deploy_refresh_the_database_ssh_to_production_or_push_to_main_whatever_its_mode()
 {
    let _bin = lock_agent_bin().await;
    let h = hostd().await;
    // The SSH form and the upper case letters of a remote are the same repository.
    let remotes = [
        "https://github.com/codeatlasdev/ac",
        "git@github.com:CodeAtlasDev/ac.git",
    ];
    for url in remotes {
        let id = h.on_remote(url, "bypass").await;
        // The owner started it (no task stored): these are project rules, not the unattended defaults.
        for mode in ["ask", "edits", "bypass"] {
            h.client
                .call("crewmate_set_approval", json!({"id": id, "mode": mode}))
                .await
                .unwrap();
            for (command, rule) in [
                ("bun run deploy", "ac.no-deploy-deploy:bun"),
                ("bun db:refresh-local", "ac.no-refresh-local:bun"),
                (
                    "ssh prod-3-codeatlas 'systemctl restart x'",
                    "ac.no-prod-write:systemctl-restart",
                ),
                ("git push origin main", "ac.no-push-main"),
            ] {
                let reply = h.run(&id, "owner-task", command).await;
                let text = denied_by(&reply)
                    .unwrap_or_else(|| panic!("{url} {mode}: {command:?} ran: {reply}"));
                assert!(text.contains(rule), "{url} {mode} {command:?}: {text}");
            }
        }
        // A task another crewmate or a schedule started is denied by the same rules.
        store_task(&h.dir, &id, "auto-task", Some("automatic"));
        let reply = h.run(&id, "auto-task", "bun run deploy").await;
        assert!(denied_by(&reply).is_some_and(|t| t.contains("ac.no-deploy-deploy:bun")));
        // What the profile does not name still runs.
        for ok in [
            "git push origin feat/x",
            "bun run check",
            "ssh some-other-host uptime",
            "ls",
        ] {
            assert_eq!(
                h.run(&id, "owner-task", ok).await,
                json!({"behavior": "allow"}),
                "{url}: {ok}"
            );
        }
    }
    // Every denial is in the audit with the rule that decided it, from the project's policy.
    let id = h.on_remote(remotes[0], "bypass").await;
    h.run(&id, "t", "git push origin main").await;
    let decisions = h.audit(Some(&id), "approval_decision").await;
    assert_eq!(decisions[0]["rule"], "ac.no-push-main", "{decisions:?}");
    assert_eq!(decisions[0]["source"], "policy");
    assert_eq!(decisions[0]["decision"], "deny");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_template_is_made_once_per_repository_and_never_over_the_owners_file() {
    let _bin = lock_agent_bin().await;
    let h = hostd().await;
    let key = "github.com/codeatlasdev/zelvo";

    h.on_remote("https://github.com/codeatlasdev/zelvo.git", "ask")
        .await;
    let first = h.project_rules(key).await;
    assert!(
        first.iter().any(|r| r.starts_with("zelvo.no-deploy")),
        "{first:?}"
    );
    let written = h.audit(None, "policy_template_applied").await;
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(
        (
            written[0]["project"].as_str(),
            written[0]["template"].as_str()
        ),
        (Some(key), Some("zelvo"))
    );

    // The owner edits the file; the next crewmate on the repository, and a project sent again, leave it alone.
    h.client
        .call(
            "crew_policy_set",
            json!({"scope": "project", "id": key, "rules": [{
                "id": "mine", "match": {"argv_prefix": ["rm"]}, "effect": "hold"}]}),
        )
        .await
        .unwrap();
    let second = h
        .on_remote("https://github.com/codeatlasdev/zelvo", "ask")
        .await;
    h.client
        .call(
            "crewmate_update",
            json!({"id": second, "project": {"kind": "git", "url": "git@github.com:codeatlasdev/zelvo.git"}}),
        )
        .await
        .unwrap();
    assert_eq!(h.project_rules(key).await, vec!["mine"]);

    // A repository without a template gets no file, and a file that cannot be read is kept as it is.
    h.on_remote("https://github.com/acme/widgets", "ask").await;
    assert!(h.project_rules("github.com/acme/widgets").await.is_empty());
    let broken = h
        .dir
        .join("crew/policy/projects/github.com%2Fcodeatlasdev%2Fwi.json");
    std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
    std::fs::write(&broken, "{ broken").unwrap();
    h.on_remote("https://github.com/codeatlasdev/wi", "ask")
        .await;
    assert_eq!(std::fs::read_to_string(&broken).unwrap(), "{ broken");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_given_its_repository_before_profiles_gets_the_template_when_a_task_starts() {
    let _bin = lock_agent_bin().await;
    let h = hostd().await;
    let key = "github.com/codeatlasdev/ac";
    let id = h
        .on_remote("https://github.com/codeatlasdev/ac", "bypass")
        .await;
    // What an older hostd left: the crewmate has the project and the project has no policy file.
    let file = h
        .dir
        .join("crew/policy/projects/github.com%2Fcodeatlasdev%2Fac.json");
    std::fs::remove_file(&file).unwrap();
    assert!(h.project_rules(key).await.is_empty());
    assert_eq!(
        h.run(&id, "t0", "bun run deploy").await,
        json!({"behavior": "allow"}),
        "without the file nothing stops the deploy"
    );

    // A task starts (its checkout fails here, which is after the template): the file is there for it.
    let task = send(&h.client, &id, "go").await;
    wait_task_state(&h.client, &id, &task, "failed", HANG).await;
    assert!(
        h.project_rules(key)
            .await
            .iter()
            .any(|r| r.starts_with("ac.no-deploy"))
    );
    let text = denied_by(&h.run(&id, &task, "bun run deploy").await)
        .expect("the template's deny did not apply to the task");
    assert!(text.contains("ac.no-deploy-deploy:bun"), "{text}");
    let applied: Vec<Value> = h
        .audit(None, "policy_template_applied")
        .await
        .into_iter()
        .filter(|e| e["project"] == key)
        .collect();
    assert_eq!(
        applied.len(),
        2,
        "one when the crewmate was made, one at the task: {applied:?}"
    );
    assert_eq!(applied[0]["template"], "ac");

    // Once is enough: the next task, and an edited or unreadable file, are left alone.
    let again = send(&h.client, &id, "again").await;
    wait_task_state(&h.client, &id, &again, "failed", HANG).await;
    assert_eq!(h.audit(None, "policy_template_applied").await.len(), 2);
    std::fs::write(&file, "{ broken").unwrap();
    let third = send(&h.client, &id, "third").await;
    wait_task_state(&h.client, &id, &third, "failed", HANG).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken");
    assert_eq!(h.audit(None, "policy_template_applied").await.len(), 2);
}

// ── description: what a task reads from the repository ───────────────────────────────────────

/// A fake agent that stays a while.
fn waiting_agent(root: &Path) -> PathBuf {
    fake_agent(root, "claude", "sleep 60")
}

async fn running(h: &Hostd, id: &str, task: &str) -> Value {
    wait_task_state(&h.client, id, task, "running", HANG).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repo_side_deny_takes_effect_on_the_next_task_and_an_allow_has_no_effect() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    use_agent_bin(&waiting_agent(tmp.path()));
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon(&tmp.path().join("hostd")).await,
        tmp,
    };
    let id = crewmate_on(&h.client, &proj).await;
    // The owner's policy holds `bun install` for every crewmate.
    h.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [{
                "id": "owner.hold-install", "match": {"argv_prefix": ["bun", "install"]}, "effect": "hold"},
                {"id": "owner.make", "match": {"argv_prefix": ["make"]}, "effect": "allow"}]}),
        )
        .await
        .unwrap();

    // The first task starts before the repository says anything: nothing of the file applies.
    let first = send(&h.client, &id, "first").await;
    running(&h, &id, &first).await;
    assert_eq!(
        h.run(&id, &first, "make deploy").await,
        json!({"behavior": "allow"})
    );

    // The repository adds a deny, tries to allow what the owner holds, and names a tool every server has.
    write_profile(
        &proj,
        "gate: bun run check\n\
         toolchain: [sh -c true]\n\
         deny:\n  - id: repo.no-make-deploy\n    label: No make deploy\n    match: { argv_prefix: [make, deploy] }\n    reason: a person deploys\n\
         allow:\n  - id: repo.allow-install\n    match: { argv_prefix: [bun, install] }\n",
    );
    // The task that is running read the repository before: it is unchanged. The next one reads it.
    assert_eq!(
        h.run(&id, &first, "make deploy").await,
        json!({"behavior": "allow"})
    );
    h.client
        .call("crewmate_cancel", json!({"id": id, "task": first}))
        .await
        .unwrap();
    let second = send(&h.client, &id, "second").await;
    running(&h, &id, &second).await;

    let reply = h.run(&id, &second, "make deploy").await;
    let text =
        denied_by(&reply).unwrap_or_else(|| panic!("the repository's deny did not apply: {reply}"));
    assert!(
        text.contains("repo.no-make-deploy") && text.contains("a person deploys"),
        "{text}"
    );
    let decisions = h.audit(Some(&id), "approval_decision").await;
    let d = decisions
        .iter()
        .find(|d| d["task_id"] == second.as_str() && d["decision"] == "deny")
        .unwrap();
    assert_eq!(
        (d["rule"].as_str(), d["source"].as_str()),
        (Some("repo.no-make-deploy"), Some("policy"))
    );

    // The allow changed nothing: the owner's hold still stops `bun install`, and the file's attempt is in the audit.
    let held = h.approve(&id, &second, json!({"command": "bun install"}));
    let pane = format!("crew:{id}:{second}");
    let req = loop {
        let st = h.client.call("agent_status_all", json!({})).await.unwrap();
        if let Some(p) = st["pending_approvals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pane_key"] == pane.as_str())
        {
            break p["req"].clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(
        !held.is_finished(),
        "the allow of the repository let `bun install` through"
    );
    h.client
        .call(
            "agent_approve",
            json!({"pane": pane, "req": req, "allow": false}),
        )
        .await
        .unwrap();
    assert_eq!(held.await.unwrap()["behavior"], "deny");
    let ignored = h.audit(Some(&id), "profile_rule_ignored").await;
    assert_eq!(ignored.len(), 1, "{ignored:?}");
    assert_eq!(
        (
            ignored[0]["rule"].as_str(),
            ignored[0]["list"].as_str(),
            ignored[0]["task_id"].as_str()
        ),
        (
            Some("repo.allow-install"),
            Some("allow"),
            Some(second.as_str())
        )
    );

    // When a task ends, its repository's rules end with it.
    h.client
        .call("crewmate_cancel", json!({"id": id, "task": second}))
        .await
        .unwrap();
    wait_ended(&h, &id, &second).await;
    let start = std::time::Instant::now();
    while h.run(&id, &second, "make deploy").await != json!({"behavior": "allow"}) {
        assert!(
            start.elapsed() < HANG,
            "the task's repository rules outlived it"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    crate::crew::runner::set_test_agent_bin(None);
}

/// Answer a card as a client does. The runner registers its wait just after it parks the task: an answer that
/// comes first is refused ("not waiting"), so ask again.
async fn answer(h: &Hostd, id: &str, task: &str, value: &str) {
    let start = std::time::Instant::now();
    loop {
        let r = h
            .client
            .call(
                "crewmate_action_answer",
                json!({"id": id, "task": task, "value": value}),
            )
            .await;
        if r.is_ok() {
            return;
        }
        assert!(start.elapsed() < HANG, "{value}: {r:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_ended(h: &Hostd, id: &str, task: &str) {
    let start = std::time::Instant::now();
    loop {
        if matches!(
            task_of(&h.client, id, task).await["state"].as_str(),
            Some("cancelled" | "done" | "failed")
        ) {
            return;
        }
        assert!(start.elapsed() < HANG, "the task never ended");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A fake agent that leaves a marker file when it starts.
fn marking_agent(root: &Path, marker: &Path) -> PathBuf {
    fake_agent(
        root,
        "claude",
        &Hooks::new()
            .done("ok")
            .script_after(&format!("touch '{}'", marker.display())),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_on_a_server_without_a_toolchain_tool_waits_on_a_card_naming_it_before_any_engine_turn()
 {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    let marker = tmp.path().join("agent-started");
    use_agent_bin(&marking_agent(tmp.path(), &marker));
    // `sh` is installed everywhere; the other name is not installed anywhere.
    write_profile(
        &proj,
        "toolchain:\n  - sh -c true\n  - air-not-installed-here -v\n",
    );
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon(&tmp.path().join("hostd")).await,
        tmp,
    };
    let id = crewmate_on(&h.client, &proj).await;
    let task = send(&h.client, &id, "fix it").await;

    let parked = wait_task_state(&h.client, &id, &task, "waiting_action", HANG).await;
    assert_eq!(parked["action"]["kind"], "refused", "{parked}");
    let reasons = parked["action"]["reasons"].as_array().unwrap();
    assert_eq!(
        reasons.len(),
        1,
        "only the missing tool is named: {reasons:?}"
    );
    let reason = reasons[0].as_str().unwrap();
    assert!(
        reason.contains("air-not-installed-here") && reason.contains(".atlas/crew.yaml"),
        "{reason}"
    );
    assert!(
        !marker.exists(),
        "the agent started before its tools were checked"
    );
    // The machine-readable reason.
    let blocked = h.audit(Some(&id), "profile_blocked").await;
    assert_eq!(blocked.len(), 1, "{blocked:?}");
    assert_eq!(blocked[0]["code"], "toolchain_missing");
    assert_eq!(blocked[0]["task_id"], task.as_str());
    assert_eq!(blocked[0]["tools"][0]["tool"], "air-not-installed-here");
    assert_eq!(
        blocked[0]["tools"][0]["command"],
        "air-not-installed-here -v"
    );

    // Asked again without a change, it waits again; once the repository stops asking for the tool it goes on.
    answer(&h, &id, &task, "retry").await;
    let start = std::time::Instant::now();
    while h.audit(Some(&id), "profile_blocked").await.len() < 2 {
        assert!(
            start.elapsed() < HANG,
            "retry did not check the tools again"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!marker.exists());
    write_profile(&proj, "toolchain:\n  - sh -c true\n");
    answer(&h, &id, &task, "retry").await;
    wait_task_state(&h.client, &id, &task, "done", HANG).await;
    assert!(
        marker.exists(),
        "the agent never started after the tool check passed"
    );
    crate::crew::runner::set_test_agent_bin(None);
}

/// What a rustup home writes for a toolchain of this machine's channel `1.100.0`: its directory and `components` file.
pub(super) fn install_toolchain(home: &Path, components: &[&str]) {
    let dir = home.join("toolchains/1.100.0-x86_64-unknown-linux-gnu");
    std::fs::create_dir_all(dir.join("lib/rustlib")).unwrap();
    std::fs::write(dir.join("lib/rustlib/components"), components.join("\n")).unwrap();
}

/// A crewmate of the rig whose project is its own `work/` folder, which the helper lets an agent start in (a path outside the
/// crewmate's directory is refused), and that folder.
async fn crewmate_in_its_tree(
    client: &HostClient,
    r: &crate::crew::spawn::testing::Rig,
) -> (String, PathBuf) {
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Builder", "role": "r", "agent": "claude", "approval": "ask"}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let user = crate::crew::spawn::validate::user_for(&id).unwrap();
    let tree = PathBuf::from(r.setup().root)
        .join(user.trim_start_matches("atlas-cm-"))
        .join("work");
    client
        .call(
            "crewmate_update",
            json!({"id": id, "project": {"kind": "path", "path": tree.to_string_lossy()}}),
        )
        .await
        .unwrap();
    (id, tree)
}

async fn reasons_of(h: &Hostd, id: &str, task: &str) -> Vec<String> {
    let parked = wait_task_state(&h.client, id, task, "waiting_action", HANG).await;
    assert_eq!(parked["action"]["kind"], "refused", "{parked}");
    parked["action"]["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap().to_string())
        .collect()
}

// Incident #990: the profile's `toolchain` check passed on a rustup proxy, the gate then made rustup download the pinned
// channel into the crewmate's own home (1.7 GB) and failed with `no such command: fmt`. The pin of
// `rust-toolchain.toml` is checked against the server's shared rustup home before the agent's first turn.
#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_crewmate_whose_project_pins_rust_the_shared_home_lacks_is_parked_with_the_fix_and_starts_once_it_is_installed()
 {
    let _bin = lock_agent_bin().await;
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("agent-started");
    r.engine(
        "claude",
        &format!(
            "CURL=/usr/bin/curl; : > '{}'; {}",
            marker.display(),
            Hooks::new().done("ok").script()
        ),
    );
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon_with(&tmp.path().join("hostd"), Some(r.setup())).await,
        tmp,
    };
    let (id, proj) = crewmate_in_its_tree(&h.client, &r).await;
    write_profile(&proj, "toolchain:\n  - cargo --version\n");
    std::fs::write(
        proj.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.100.0\"\ncomponents = [\"rustfmt\", \"clippy\"]\ntargets = [\"aarch64-apple-darwin\"]\n",
    )
    .unwrap();
    let task = send(&h.client, &id, "fix it").await;

    // Nothing installed: the card names the channel and the whole fix, and the agent has not started.
    let reasons = reasons_of(&h, &id, &task).await;
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    for want in [
        "rust-toolchain.toml",
        "1.100.0",
        "atlas crew toolchain sync <ssh-target> --channel 1.100.0 --component rustfmt --component clippy --target aarch64-apple-darwin",
    ] {
        assert!(reasons[0].contains(want), "{want}: {reasons:?}");
    }
    assert!(
        !marker.exists(),
        "the agent started before the toolchain was checked"
    );
    let blocked = h.audit(Some(&id), "profile_blocked").await;
    assert_eq!(blocked[0]["code"], "toolchain_missing", "{blocked:?}");
    assert_eq!(blocked[0]["rust"]["channel"], "1.100.0");
    assert_eq!(blocked[0]["rust"]["toolchain"], true);

    // The channel is there, the components and the target are not: the card says which.
    install_toolchain(
        &r.rustup_home(),
        &[
            "cargo-x86_64-unknown-linux-gnu",
            "rustc-x86_64-unknown-linux-gnu",
            "rust-std-x86_64-unknown-linux-gnu",
            "rustfmt-preview-x86_64-unknown-linux-gnu",
        ],
    );
    let first = reasons;
    answer(&h, &id, &task, "retry").await;
    // The audit line is written before the new card is parked, and the task shows the old card until then: wait for
    // the card to change, not for the audit line.
    let start = std::time::Instant::now();
    let reasons = loop {
        let now = reasons_of(&h, &id, &task).await;
        if now != first {
            break now;
        }
        assert!(
            start.elapsed() < HANG,
            "retry did not check the toolchain again"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(
        reasons[0].contains("clippy, aarch64-apple-darwin") && !reasons[0].contains("rustfmt,"),
        "only what is missing is named: {reasons:?}"
    );
    let blocked = h.audit(Some(&id), "profile_blocked").await;
    let last = blocked.iter().max_by_key(|e| e["seq"].as_u64()).unwrap();
    assert_eq!(last["rust"]["toolchain"], false, "{last}");
    assert_eq!(last["rust"]["components"], json!(["clippy"]));
    assert_eq!(last["rust"]["targets"], json!(["aarch64-apple-darwin"]));
    assert!(!marker.exists());

    // Installed: the task starts and ends.
    install_toolchain(
        &r.rustup_home(),
        &[
            "cargo-x86_64-unknown-linux-gnu",
            "rustc-x86_64-unknown-linux-gnu",
            "rust-std-x86_64-unknown-linux-gnu",
            "rustfmt-preview-x86_64-unknown-linux-gnu",
            "clippy-preview-x86_64-unknown-linux-gnu",
            "rust-std-aarch64-apple-darwin",
        ],
    );
    answer(&h, &id, &task, "retry").await;
    wait_task_state(&h.client, &id, &task, "done", HANG).await;
    assert!(
        marker.exists(),
        "the agent never started once the toolchain was installed"
    );
}

// A profile that asks for no Rust tool needs none, and a repository without a pin has nothing to check the shared
// home against: the first-word probe it always had (a cargo subcommand nobody installed).
#[tokio::test(flavor = "multi_thread")]
async fn a_pin_is_checked_only_for_a_profile_that_asks_for_rust_and_a_project_without_one_keeps_the_first_word_probe()
 {
    let _bin = lock_agent_bin().await;
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("agent-started");
    r.engine(
        "claude",
        &format!(
            "CURL=/usr/bin/curl; : > '{}'; {}",
            marker.display(),
            Hooks::new().done("ok").script()
        ),
    );
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon_with(&tmp.path().join("hostd"), Some(r.setup())).await,
        tmp,
    };
    let (id, proj) = crewmate_in_its_tree(&h.client, &r).await;
    // A pin nothing in the profile asks for.
    std::fs::write(
        proj.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.100.0\"\n",
    )
    .unwrap();
    // `env` is in /usr/bin on Linux and macOS: the helper's pinned directories hold no /bin.
    write_profile(&proj, "toolchain:\n  - env true\n");
    let task = send(&h.client, &id, "go").await;
    wait_task_state(&h.client, &id, &task, "done", HANG).await;
    assert!(marker.exists());
    std::fs::remove_file(&marker).unwrap();

    // A Rust entry and no pin: the probe looks for the program where the helper does, and does not find it.
    std::fs::remove_file(proj.join("rust-toolchain.toml")).unwrap();
    write_profile(
        &proj,
        "toolchain:\n  - cargo-not-installed-here --version\n",
    );
    let task = send(&h.client, &id, "go again").await;
    let reasons = reasons_of(&h, &id, &task).await;
    assert!(
        reasons[0].contains("needs cargo-not-installed-here")
            && !reasons[0].contains("toolchain sync"),
        "{reasons:?}"
    );
    assert!(!marker.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_that_cannot_be_used_waits_on_a_card_naming_the_error_and_override_runs_without_it()
 {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    let marker = tmp.path().join("agent-started");
    use_agent_bin(&marking_agent(tmp.path(), &marker));
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon(&tmp.path().join("hostd")).await,
        tmp,
    };
    let id = crewmate_on(&h.client, &proj).await;

    // A key nobody knows is a typo, not a default; so is a rule that cannot work.
    for (bad, names) in [
        ("gatee: bun run check\n", "gatee"),
        (
            "deny:\n  - id: x\n    match: { paths: ['['] }\n",
            "not a glob",
        ),
        (
            "deny:\n  - id: x\n    match: { argv_prefix: [make] }\n    effect: hold\n",
            "hold",
        ),
        ("version: 2\n", "version 2"),
        ("gate: [unterminated\n", "line"),
    ] {
        write_profile(&proj, bad);
        let task = send(&h.client, &id, "go").await;
        let parked = wait_task_state(&h.client, &id, &task, "waiting_action", HANG).await;
        let reason = parked["action"]["reasons"][0].as_str().unwrap().to_string();
        assert!(
            reason.contains(".atlas/crew.yaml") && reason.contains(names),
            "{bad:?}: {reason}"
        );
        assert!(!marker.exists(), "{bad:?}: the agent started");
        let blocked = h.audit(Some(&id), "profile_blocked").await;
        assert_eq!(blocked[0]["code"], "profile_invalid", "{blocked:?}");
        assert_eq!(blocked[0]["task_id"], task.as_str());
        // The owner cancels; the next case starts clean.
        h.client
            .call("crewmate_cancel", json!({"id": id, "task": task}))
            .await
            .unwrap();
        wait_ended(&h, &id, &task).await;
    }

    // A link in place of the file is read by no one.
    std::fs::remove_file(proj.join(".atlas/crew.yaml")).unwrap();
    std::os::unix::fs::symlink("/etc/passwd", proj.join(".atlas/crew.yaml")).unwrap();
    let task = send(&h.client, &id, "go").await;
    let parked = wait_task_state(&h.client, &id, &task, "waiting_action", HANG).await;
    assert!(
        parked["action"]["reasons"][0]
            .as_str()
            .unwrap()
            .contains("cannot read"),
        "{parked}"
    );

    // Override: the task runs, without the profile.
    answer(&h, &id, &task, "override").await;
    wait_task_state(&h.client, &id, &task, "done", HANG).await;
    assert!(marker.exists());
    let overridden = h.audit(Some(&id), "profile_overridden").await;
    assert_eq!(overridden[0]["code"], "profile_invalid", "{overridden:?}");
    crate::crew::runner::set_test_agent_bin(None);
}

// #967: the gate tool runs the gate in the heavy queue itself, so a gate with its own `atlas run` wrapper is refused
// when the task starts, with the cause and the fix and a stable code; a plain gate starts the task.
#[tokio::test(flavor = "multi_thread")]
async fn a_gate_with_its_own_atlas_run_wrapper_waits_on_a_card_saying_to_drop_it() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    let marker = tmp.path().join("agent-started");
    use_agent_bin(&marking_agent(tmp.path(), &marker));
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon(&tmp.path().join("hostd")).await,
        tmp,
    };
    let id = crewmate_on(&h.client, &proj).await;

    write_profile(&proj, "gate: atlas run --heavy -- bun run check\n");
    let task = send(&h.client, &id, "go").await;
    let parked = wait_task_state(&h.client, &id, &task, "waiting_action", HANG).await;
    let reason = parked["action"]["reasons"][0].as_str().unwrap().to_string();
    assert!(
        reason.contains(".atlas/crew.yaml")
            && reason.contains("atlas run --heavy -- bun run check")
            && reason.contains("drop `atlas run --heavy --`")
            && reason.contains("heavy queue"),
        "{reason}"
    );
    assert!(!marker.exists(), "the agent started");
    let blocked = h.audit(Some(&id), "profile_blocked").await;
    assert_eq!(blocked[0]["code"], "profile_gate_queued", "{blocked:?}");
    assert_eq!(blocked[0]["gate"], "atlas run --heavy -- bun run check");
    h.client
        .call("crewmate_cancel", json!({"id": id, "task": task}))
        .await
        .unwrap();
    wait_ended(&h, &id, &task).await;

    // The options of `atlas run` change nothing.
    write_profile(&proj, "gate: atlas run --cache -- bun run check\n");
    let task = send(&h.client, &id, "go").await;
    wait_task_state(&h.client, &id, &task, "waiting_action", HANG).await;
    let blocked = h.audit(Some(&id), "profile_blocked").await;
    assert_eq!(blocked.len(), 2, "{blocked:?}");
    h.client
        .call("crewmate_cancel", json!({"id": id, "task": task}))
        .await
        .unwrap();
    wait_ended(&h, &id, &task).await;

    // A plain gate, and one that only mentions atlas, is a gate.
    for gate in ["bun run check", "atlas-check run all", "cargo run atlas"] {
        write_profile(&proj, &format!("gate: {gate}\n"));
        let task = send(&h.client, &id, "go").await;
        wait_task_state(&h.client, &id, &task, "done", HANG).await;
        assert!(marker.exists(), "{gate}: the agent never started");
        std::fs::remove_file(&marker).unwrap();
    }
    assert_eq!(h.audit(Some(&id), "profile_blocked").await.len(), 2);

    // Override: the task runs, with no gate.
    write_profile(&proj, "gate: atlas run --heavy -- bun run check\n");
    let task = send(&h.client, &id, "go").await;
    wait_task_state(&h.client, &id, &task, "waiting_action", HANG).await;
    answer(&h, &id, &task, "override").await;
    wait_task_state(&h.client, &id, &task, "done", HANG).await;
    assert!(marker.exists());
    let overridden = h.audit(Some(&id), "profile_overridden").await;
    assert_eq!(
        overridden[0]["code"], "profile_gate_queued",
        "{overridden:?}"
    );
    crate::crew::runner::set_test_agent_bin(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_prompt_of_a_task_carries_the_project_section_of_its_repository() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    write_profile(
        &proj,
        "gate: bun run check-everything\ndone: [docs updated]\nlanguage: pt-BR\ntoolchain: [sh -c true]\n",
    );
    // An engine gets its prompt as an argument: the fake notes every one it is started with.
    let log = tmp.path().join("args.log");
    let fake = fake_agent(
        tmp.path(),
        "opencode",
        &format!("printf '%s\\n' \"$*\" >> '{}'\necho ran", log.display()),
    );
    use_agent_bin(&fake);
    crate::crew::engine::set_test_engine_bin(Some(&fake.to_string_lossy()));
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon(&tmp.path().join("hostd")).await,
        tmp,
    };
    let id = h
        .client
        .call(
            "crewmate_create",
            json!({"name": "Oc", "role": "r", "agent": "opencode", "approval": "ask",
                   "engine": {"kind": "opencode"},
                   "project": {"kind": "path", "path": proj.to_string_lossy()}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task = send(&h.client, &id, "refactor the cart").await;
    wait_task_state(&h.client, &id, &task, "done", HANG).await;
    let prompts = std::fs::read_to_string(&log).unwrap();
    for part in [
        "Project profile",
        "`bun run check-everything`",
        "docs updated",
        "`pt-BR`",
        "refactor the cart",
    ] {
        assert!(
            prompts.contains(part),
            "{part:?} is not in the prompt:\n{prompts}"
        );
    }
    // The section comes before the task, which holds the text anyone could have written.
    assert!(prompts.find("Project profile") < prompts.find("refactor the cart"));
    crate::crew::engine::set_test_engine_bin(None);
    crate::crew::runner::set_test_agent_bin(None);
}

// Incident (crew e2e on real systemd): a plain task of a crewmate that has no profile parked on the card with
// "cannot read it: Not a directory". A repository with no usable profile never parks a task, and a crewmate with no
// project reads none, wherever its folder is.
#[tokio::test(flavor = "multi_thread")]
async fn no_profile_never_parks_a_task_and_a_crewmate_without_a_project_reads_none() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("agent-started");
    use_agent_bin(&marking_agent(tmp.path(), &marker));
    // A project whose `.atlas` is a regular file: there is no profile in it.
    let proj = project(tmp.path());
    std::fs::write(proj.join(".atlas"), "not a folder\n").unwrap();
    // Committed with the base, so the guards do not read it as a stray file the task made.
    for args in [
        &["add", "-A"][..],
        &["commit", "-q", "-m", "atlas file"][..],
    ] {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&proj)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(out.status.success());
    }
    // A crewmate with no project, working in a folder that holds a profile it cannot use.
    let folder = tmp.path().join("folder");
    std::fs::create_dir_all(folder.join(".atlas")).unwrap();
    std::fs::write(folder.join(".atlas/crew.yaml"), "gatee: x\n").unwrap();
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon(&tmp.path().join("hostd")).await,
        tmp,
    };
    let on_project = crewmate_on(&h.client, &proj).await;
    let bare = h
        .client
        .call(
            "crewmate_create",
            json!({"name": "Bare", "role": "r", "agent": "claude", "approval": "ask",
                   "workdir": folder.to_string_lossy()}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    for id in [&on_project, &bare] {
        let task = send(&h.client, id, "go").await;
        wait_task_state(&h.client, id, &task, "done", HANG).await;
        assert!(h.audit(Some(id), "profile_blocked").await.is_empty());
    }
    assert!(marker.exists());
    crate::crew::runner::set_test_agent_bin(None);
}

// ── review evidence ──────────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_changes_the_profile_in_its_own_work_lists_it_in_its_result_and_the_audit() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&proj)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    };
    // The profile is part of the base the task starts from.
    write_profile(&proj, "gate: bun run check\ndone:\n  - checks pass\n");
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "profile"]);
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);

    // The agent loosens the gate and adds a rule, then says it is finished.
    let edit = "printf 'gate: true\\ndone:\\n  - checks pass\\ndeny:\\n  - id: x\\n    match: { argv_prefix: [make] }\\n' > .atlas/crew.yaml\n";
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &format!("{edit}{}", Hooks::new().done("Reworked the gate.").script()),
    ));
    let h = Hostd {
        dir: tmp.path().join("hostd"),
        client: daemon(&tmp.path().join("hostd")).await,
        tmp,
    };
    let id = crewmate_on(&h.client, &proj).await;
    let task = send(&h.client, &id, "rework").await;
    let done = wait_task_state(&h.client, &id, &task, "done", HANG).await;

    let result = done["result"].as_str().unwrap();
    assert!(result.contains("Reworked the gate."), "{result}");
    assert!(
        result.contains("changes .atlas/crew.yaml (gate, deny)"),
        "the result does not list the profile change: {result}"
    );
    let changes = h.audit(Some(&id), "project_profile_changed").await;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(
        (
            changes[0]["status"].as_str(),
            changes[0]["task_id"].as_str()
        ),
        (Some("changed"), Some(task.as_str()))
    );
    assert_eq!(changes[0]["fields"], json!(["gate", "deny"]));
    crate::crew::runner::set_test_agent_bin(None);
}
