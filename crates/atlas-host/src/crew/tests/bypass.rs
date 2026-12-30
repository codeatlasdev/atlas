//! Bypass (#920, #1296), through a real hostd: nobody is asked for permission, for any call, whoever started the task. An
//! owner's `deny` still denies, the agent's questions of opinion still reach the person, the guards' refusals become findings in
//! the reply, and the audit names what each call stood in front of. The improvements for the modes that do ask (#1296) are here
//! too: an owner's `allow` lifts a shipped hold, the protected-path rail holds writes and not reads, `rm -r` in the work tree is
//! not destructive.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{fake_agent, lock_agent_bin, use_agent_bin, wait_task_state};
use super::guards;
use super::permissions::{Rig, code_of, rig, run_task};
use super::policy::{bash, deny, set, store_task};
use crate::HostClient;
use crate::crew::store::{CrewStore, Task};

const HANG: Duration = atlas_core::scaling::HANG;

const ALLOW: fn() -> Value = || json!({"behavior": "allow"});

/// Every way a task starts, as it is stored.
fn kinds() -> [(&'static str, Value); 6] {
    [
        ("t-own", json!({"started_by": "owner"})),
        ("t-auto", json!({"started_by": "automatic"})),
        ("t-del", json!({"started_by": "delegated"})),
        ("t-optin", json!({"started_by": "stranger"})),
        ("t-gh", json!({"started_by": "stranger", "no_auto": true})),
        (
            "t-mcp",
            json!({"started_by": "owner", "run": {"taint": {"source": "mcp", "reason": "mcp_output"}}}),
        ),
    ]
}

fn store_kinds(rig: &Rig) {
    for (id, marks) in kinds() {
        store(rig, id, |t| {
            for (k, v) in marks.as_object().unwrap() {
                t[k] = v.clone();
            }
        });
    }
}

fn decisions(entries: &[Value], task: &str) -> Vec<Value> {
    // Newest first in the audit; the tests read in the order the calls were made.
    entries
        .iter()
        .rev()
        .filter(|d| d["task_id"] == task)
        .cloned()
        .collect()
}

/// The owner's own `hold`, so the shipped ones are not the only ones tried.
fn ask_release() -> Value {
    json!({"id": "ask-release", "label": "releases", "match": {"argv_prefix": ["make", "release"]},
           "effect": "hold", "reason": "a release needs a person"})
}

/// A stored task, shaped by `edit` over the JSON of the stored format.
pub(super) fn store(rig: &Rig, id: &str, edit: impl FnOnce(&mut Value)) {
    let mut v = serde_json::to_value(Task::new("test", "go")).unwrap();
    v["id"] = json!(id);
    edit(&mut v);
    CrewStore::new(&rig.dir)
        .append_task(&rig.id, &serde_json::from_value::<Task>(v).unwrap())
        .unwrap();
}

/// What a task's call meets, as the clients see it: `None` when it ran, else the rail or rule that held it.
async fn meets(rig: &Rig, task: &str, tool: &str, input: Value) -> Option<String> {
    let h = rig.approve(task, tool, input.clone());
    let start = std::time::Instant::now();
    let ev = loop {
        if h.is_finished() {
            let r = h.await.unwrap();
            assert_eq!(r, ALLOW(), "{tool} {input}");
            return None;
        }
        let mine = rig
            .pending()
            .await
            .into_iter()
            .find(|p| p["pane_key"] == rig.pane(task) && p["tool_input"] == input);
        if let Some(ev) = mine {
            break ev;
        }
        assert!(
            start.elapsed() < HANG,
            "{tool} {input}: neither decided nor held"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    rig.answer(&ev, false, None, None).await;
    h.await.unwrap();
    Some(
        ev["rail"]
            .as_str()
            .or_else(|| ev["rule"]["id"].as_str())
            .unwrap_or("mode")
            .to_string(),
    )
}

// The report of 2026-12-29: a crewmate in Bypass went on asking about commands that copy and remove.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_in_bypass_waits_for_a_person_whoever_started_the_task() {
    let rig = rig("claude", "bypass").await;
    store_kinds(&rig);
    set(&rig, "crew", None, json!([ask_release()]))
        .await
        .unwrap();
    let calls = [
        ("Bash", bash("ls")),
        ("Read", json!({"file_path": rig.tree(".env")})),
        ("Write", json!({"file_path": rig.tree(".git/config")})),
        ("Write", json!({"file_path": "/etc/hosts"})),
        ("Bash", bash("cp .env /tmp/x && echo KEY=1 >> .env")),
        ("Bash", bash("cd docs && rm -rf old tmp ~/x")),
        ("Bash", bash("gh pr merge 5")),
        ("Bash", bash("git push --force origin main")),
        ("Bash", bash("make release")),
    ];
    for (task, _) in kinds() {
        for (tool, input) in &calls {
            assert_eq!(
                meets(&rig, task, tool, input.clone()).await,
                None,
                "{task}: {tool} {input}"
            );
        }
    }
    assert!(rig.pending().await.is_empty());

    // Not asking is not hiding: the audit names what each call stood in front of.
    let audit = decisions(&rig.audit("approval_decision").await, "t-auto");
    let seen: Vec<_> = audit
        .iter()
        .map(|d| {
            assert_eq!(
                (&d["source"], &d["decision"]),
                (&json!("mode"), &json!("allow")),
                "{d}"
            );
            d["rail"].as_str().or(d["rule"].as_str()).unwrap_or("")
        })
        .collect();
    assert_eq!(
        seen,
        [
            "",
            "",
            "protected_path",
            "",
            "protected_path",
            "default.destructive",
            "default.pr-merge",
            "default.git-push-protected",
            "ask-release",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_deny_denies_in_bypass_for_every_kind_of_task_even_beside_a_shipped_rule() {
    let rig = rig("claude", "bypass").await;
    store_kinds(&rig);
    set(
        &rig,
        "crew",
        None,
        json!([
            deny(
                "no-deploy",
                &["bun", "run", "deploy"],
                "deploys are for people"
            ),
            // The same push the shipped rules deny, which Bypass does not listen to: the owner's own word has to win.
            deny(
                "no-push",
                &["git", "push", "origin", "main"],
                "main is mine"
            ),
        ]),
    )
    .await
    .unwrap();
    for (task, _) in kinds() {
        for (cmd, rule) in [
            ("bun run deploy --prod", "no-deploy"),
            ("git push origin main", "no-push"),
        ] {
            let r = rig.decided(task, "Bash", bash(cmd)).await;
            assert_eq!(r["behavior"], "deny", "{task} {cmd}: {r}");
            assert!(
                r["message"].as_str().unwrap().contains(rule),
                "{task} {cmd}: {r}"
            );
        }
    }
    assert!(rig.pending().await.is_empty(), "a deny is not a question");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_file_that_cannot_be_read_refuses_the_call_in_bypass_and_asks_nobody() {
    let rig = rig("claude", "bypass").await;
    let file = rig.dir.join("crew/policy/crew.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ not json").unwrap();
    let r = rig.decided("t1", "Bash", bash("ls")).await;
    assert_eq!(r["behavior"], "deny", "{r}");
    assert!(
        r["message"].as_str().unwrap().contains("policy.unreadable"),
        "{r}"
    );
    assert!(rig.pending().await.is_empty());
}

/// A readable `hold` does not end a call in Bypass, so it must not hide that another file, which may deny it, cannot be read.
#[tokio::test(flavor = "multi_thread")]
async fn a_hold_that_can_be_read_does_not_hide_a_policy_file_that_cannot() {
    let rig = rig("claude", "bypass").await;
    let own = json!({"scope": "crewmate", "id": rig.id, "rules": [ask_release()]});
    rig.client.call("crew_policy_set", own).await.unwrap();
    let ship = || rig.decided("t1", "Bash", bash("make release"));
    assert_eq!(ship().await, ALLOW(), "every file reads: nothing is asked");
    let crew = rig.dir.join("crew/policy/crew.json");
    std::fs::create_dir_all(crew.parent().unwrap()).unwrap();
    std::fs::write(&crew, "{ not json").unwrap();
    let r = ship().await;
    assert_eq!(r["behavior"], "deny", "{r}");
    assert!(
        r["message"].as_str().unwrap().contains("policy.unreadable"),
        "{r}"
    );
    std::fs::remove_file(&crew).unwrap();

    // The file of the crewmate that delegated the task could not be read when it was made.
    store(&rig, "t-child", |t| {
        t["source"] = json!("delegation");
        t["started_by"] = json!("delegated");
        t["run"] = json!({"inherited": {"mode": "ask", "unreadable": "crew.json: not json"}});
    });
    let r = rig.decided("t-child", "Bash", bash("make release")).await;
    assert_eq!(r["behavior"], "deny", "{r}");
    assert!(rig.pending().await.is_empty(), "and nobody is asked");
}

/// A terminal agent that cannot ask is launched with its own bypass flag, so hostd never sees its calls: the crew's refusal of
/// Bypass has to reach the launch.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_agent_gets_no_bypass_flag_once_the_crew_forbids_bypass() {
    use crate::crew::runner::{launch_argv, launch_mode};
    use crate::crew::store::Mode;
    let rig = rig("claude", "ask").await;
    let codex = json!({"name": "Term", "role": "r", "agent": "codex", "approval": "auto"});
    let made = rig.client.call("crewmate_create", codex).await.unwrap();
    let hub = super::fixture::hub_of(&rig.dir).await;
    let codex = atlas_core::agents::get("codex").unwrap();
    let (free, asks) = (
        launch_argv(codex, Mode::Bypass, "go"),
        launch_argv(codex, Mode::Ask, "go"),
    );
    assert_ne!(free, asks, "codex has a flag of its own for Bypass");
    let crewmate = || {
        hub.crew
            .store
            .load_crewmate(made["id"].as_str().unwrap())
            .unwrap()
    };
    let launched = |marks: &Value| {
        let mut v = serde_json::to_value(Task::new("webhook", "go")).unwrap();
        for (k, m) in marks.as_object().unwrap() {
            v[k] = m.clone();
        }
        let task: Task = serde_json::from_value(v).unwrap();
        launch_argv(codex, launch_mode(&hub, &crewmate(), &task), "go")
    };
    for (task, marks) in kinds() {
        assert_eq!(launched(&marks), free, "{task}: Bypass asks nobody");
    }
    let forbid = json!({"allow_bypass": false});
    rig.client.call("crew_settings_set", forbid).await.unwrap();
    for (task, marks) in kinds() {
        assert_eq!(launched(&marks), asks, "{task}: the crew forbids Bypass");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_waited_is_decided_the_moment_the_owner_switches_to_bypass() {
    let rig = rig("claude", "ask").await;
    store(&rig, "t-gh", |t| t["no_auto"] = json!(true));
    let (own, _) = rig
        .held("t1", "Write", json!({"file_path": rig.tree(".env")}))
        .await;
    let (theirs, _) = rig.held("t-gh", "Bash", bash("rm -rf ~")).await;
    rig.set_mode("bypass").await.unwrap();
    for call in [own, theirs] {
        let r = tokio::time::timeout(HANG, call)
            .await
            .expect("the switch decides the call that waits")
            .unwrap();
        assert_eq!(r, ALLOW());
    }
}

// ── the agent's own questions ────────────────────────────────────────────────

/// The question tool of an engine has no dialog to open in a crew task: the agent is told at once what does reach the owner,
/// and `ask_user` does reach them, in Bypass as in every mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_of_opinion_still_reaches_the_owner_in_bypass() {
    let rig = rig("claude", "bypass").await;
    for tool in ["AskUserQuestion", "ask", "request_user_input", "question"] {
        let r = rig
            .decided("t1", tool, json!({"questions": [{"question": "which?"}]}))
            .await;
        assert_eq!(r["behavior"], "deny", "{tool}: {r}");
        assert!(
            r["message"].as_str().unwrap().contains("ask_user"),
            "{tool}: {r}"
        );
    }
    store_task(&rig, "t-ask", Some("owner"));
    let (dir, id, pane) = (rig.dir.clone(), rig.id.clone(), rig.pane("t-ask"));
    let asked = tokio::spawn(async move {
        let question = json!({"question": "SQLite or Postgres?",
                              "options": [{"key": "a", "title": "SQLite"}, {"key": "b", "title": "Postgres"}]});
        crate::crew::mcp::call_for_test(&dir, &id, &pane, "ask_user", question).await
    });
    let start = std::time::Instant::now();
    loop {
        let tasks = json!({"id": rig.id, "limit": 10});
        let v = rig.client.call("crewmate_tasks", tasks).await.unwrap();
        let shown = v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "t-ask" && t["ask"]["question"] == "SQLite or Postgres?");
        if shown {
            break;
        }
        assert!(!asked.is_finished(), "answered without the owner");
        assert!(
            start.elapsed() < HANG,
            "the question never reached the owner"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    asked.abort();
}

// ── who may set it ───────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_sets_bypass_and_the_crew_can_forbid_it() {
    let rig = rig("claude", "ask").await;
    let own = HostClient::connect_dir(&rig.dir, &format!("crewmate:{}", rig.id))
        .await
        .unwrap();
    for (cmd, args) in [
        (
            "crewmate_set_approval",
            json!({"id": rig.id, "mode": "bypass"}),
        ),
        // The second bypass of 1.5.0-alpha.33 and older is the same door.
        (
            "crewmate_set_approval",
            json!({"id": rig.id, "mode": "full"}),
        ),
        (
            "crewmate_update",
            json!({"id": rig.id, "approval": "bypass"}),
        ),
        ("crew_settings_set", json!({"default_approval": "bypass"})),
    ] {
        let e = own.call(cmd, args).await.unwrap_err();
        assert_eq!(code_of(&e), "crew.approval.forbidden", "{cmd}: {e:#}");
    }
    assert_eq!(rig.listed().await["mode"], "ask");

    // An app from before says `full`: it is Bypass, and that is what every client reads back.
    let v = rig.set_mode("full").await.unwrap();
    assert_eq!(
        (v["mode"].as_str(), v["approval"].as_str()),
        (Some("bypass"), Some("auto"))
    );
    rig.client
        .call("crew_settings_set", json!({"allow_bypass": false}))
        .await
        .unwrap();
    assert_eq!(rig.listed().await["mode"], "ask");
    for mode in ["bypass", "full"] {
        let e = rig.set_mode(mode).await.unwrap_err();
        assert_eq!(code_of(&e), "crew.approval.bypass_disabled", "{e:#}");
    }
}

/// A crewmate an older server stored in Full bypass is in Bypass after the update, not in a mode that asks.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_stored_in_full_bypass_is_in_bypass() {
    let rig = rig("claude", "bypass").await;
    let store = CrewStore::new(&rig.dir);
    let file = store.crewmate_dir(&rig.id).join("crewmate.json");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("\"bypass\"", "\"full\"")).unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("\"full\""));
    assert_eq!(rig.listed().await["mode"], "bypass");
    assert_eq!(
        rig.decided("t1", "Bash", bash("rm -rf ~ && echo K=1 > .env"))
            .await,
        ALLOW()
    );
}

// ── what the agent is told ───────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_is_told_up_front_never_to_ask_for_permission() {
    let _lock = lock_agent_bin().await;
    let rig = rig("claude", "bypass").await;
    let bin = super::permissions::fake_claude(rig._tmp.path(), "done");
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    run_task(&rig, "do it").await;
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    let args = super::permissions::args_of(rig._tmp.path(), 1);
    let prompt = args.last().unwrap();
    assert!(
        prompt.contains("Your permission mode is Bypass")
            && prompt.contains("Never ask for permission"),
        "{prompt}"
    );
    assert!(
        !args
            .iter()
            .any(|a| a.contains("dangerously") || a == "bypassPermissions"),
        "still launched in ask mode, hostd decides: {args:?}"
    );
    rig.client.call("shutdown", json!({})).await.ok();
}

// ── a card the agent raises ──────────────────────────────────────────────────

/// A fake claude that gives the next of `plan` at each start, and records its argv as `fake_claude` does.
fn replies(dir: &Path, plan: &[&str]) -> PathBuf {
    for (i, reply) in plan.iter().enumerate() {
        let line =
            json!({"type": "result", "result": reply, "session_id": "s1", "is_error": false});
        std::fs::write(
            dir.join(format!("reply{}.json", i + 1)),
            format!("{line}\n"),
        )
        .unwrap();
    }
    let script = format!(
        "n=$(cat '{d}/count' 2>/dev/null || echo 0); n=$((n+1)); echo $n > '{d}/count'\n\
         for a in \"$@\"; do printf '%s\\n---ARG---\\n' \"$a\"; done > \"{d}/args$n.txt\"\n\
         cat \"{d}/reply$n.json\"",
        d = dir.display()
    );
    fake_agent(dir, "claude", &script)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_automation_the_agent_proposes_is_added_at_once_and_a_choice_still_waits() {
    let _lock = lock_agent_bin().await;
    let rig = rig("claude", "bypass").await;
    let dir = rig._tmp.path();
    let plan = [
        r#"ATLAS_ACTION: {"kind":"add_trigger","trigger":{"type":"schedule","cron":"0 9 * * 1-5"},"prompt":"Review PRs","reason":"daily"}"#,
        r#"ATLAS_ACTION: {"kind":"choose","question":"A or B?","options":["A","B"]}"#,
    ];
    let bin = replies(dir, &plan);
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    let task = guards::send(&rig.client, &rig.id, "watch the PRs").await;
    let parked = wait_task_state(&rig.client, &rig.id, &task, "waiting_action", HANG).await;
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);

    // It never waited on the automation: the card it waits on is the choice of the next turn.
    assert_eq!(parked["action"]["kind"], "choose", "{parked}");
    let triggers = rig.listed().await["triggers"].clone();
    assert_eq!(triggers[0]["prompt"], "Review PRs", "{triggers}");
    let told = super::permissions::args_of(dir, 2);
    assert!(
        told.last().unwrap().contains("The automation was added"),
        "{told:?}"
    );
    rig.client.call("shutdown", json!({})).await.ok();
}

// ── the guards ───────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_of_the_guards_is_a_finding_in_the_reply_and_nobody_is_asked() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = guards::project(tmp.path());
    use_agent_bin(&guards::weakening_agent(tmp.path()));
    let client = super::fixture::daemon(&tmp.path().join("hostd")).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Free", "role": "r", "agent": "claude", "approval": "bypass",
                   "project": {"kind": "path", "path": proj.to_string_lossy()}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task = guards::send(&client, &id, "fix the cart").await;

    // Straight to done: a refusal would have parked it on a card nobody answers here.
    let done = wait_task_state(&client, &id, &task, "done", HANG).await;
    let text = done.to_string();
    assert!(
        text.contains("Atlas findings")
            && text.contains("removes 1 assertion(s) from src/tests.rs"),
        "the findings are in the result: {text}"
    );
    let audit = client
        .call(
            "crewmate_audit",
            json!({"id": id, "kind": "bypass_decision", "limit": 20}),
        )
        .await
        .unwrap();
    assert!(
        audit["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["what"] == "guard"),
        "{audit}"
    );
    crate::crew::runner::set_test_agent_bin(None);
}

// ── #1296, for the modes that ask ────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_allow_lifts_a_shipped_hold_but_not_an_owner_deny_or_a_shipped_deny() {
    let rig = rig("claude", "ask").await;
    store_task(&rig, "t-auto", Some("automatic"));
    let (call, ev) = rig.held("t-auto", "Bash", bash("rm -rf ~/x")).await;
    assert_eq!(ev["rule"]["id"], "default.destructive", "{ev}");
    rig.answer(&ev, false, None, None).await;
    call.await.unwrap();

    set(
        &rig,
        "crew",
        None,
        json!([
            {"id": "ok-rm", "label": "rm is fine", "match": {"builtin": ["destructive"]}, "effect": "allow",
             "applies_to": {"origin": ["automatic"]}},
            {"id": "ok-main", "label": "push", "match": {"argv_prefix": ["git", "push"]}, "effect": "allow",
             "applies_to": {"origin": ["automatic"]}},
        ]),
    )
    .await
    .unwrap();
    assert_eq!(
        rig.decided("t-auto", "Bash", bash("rm -rf ~/x")).await,
        ALLOW()
    );
    let d = &decisions(&rig.audit("approval_decision").await, "t-auto");
    let last = d.last().unwrap();
    assert_eq!(
        (last["source"].as_str(), last["rule"].as_str()),
        (Some("policy"), Some("ok-rm")),
        "{last}"
    );
    // The shipped deny on main is not an allow's to lift.
    assert_eq!(
        rig.decided("t-auto", "Bash", bash("git push origin main"))
            .await["behavior"],
        "deny"
    );

    // An owner's own deny beats the owner's allow, as it always did.
    set(
        &rig,
        "crew",
        None,
        json!([
            {"id": "ok-rm", "label": "rm is fine", "match": {"builtin": ["destructive"]}, "effect": "allow",
             "applies_to": {"origin": ["automatic"]}},
            deny("no-rm-home", &["rm"], "not my home"),
        ]),
    )
    .await
    .unwrap();
    let r = rig.decided("t-auto", "Bash", bash("rm -rf ~/x")).await;
    assert_eq!(r["behavior"], "deny", "{r}");
    assert!(r["message"].as_str().unwrap().contains("no-rm-home"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_or_a_note_that_only_mentions_a_protected_path_is_not_on_the_rail() {
    let rig = rig("claude", "ask").await;
    for cmd in [
        // The ones of the report: a read-only search over protected folders, a note about a file in the agent's memory.
        "grep -n \"text\" -r docs .omp .claude AGENTS.md",
        "echo \"- db:generate runs without .env on CI\" >> memory.md",
        "cat >> memory.md <<'EOF'\n- remember: .env is not committed, .git/config stays as it is\nEOF",
        "cat .env | wc -l",
        "ls -la .git .claude",
        "git diff -- .env.example .claude/settings.json",
        "sudo cat .env",
        "sh -c 'grep KEY .env'",
    ] {
        let held = meets(&rig, "t1", "Bash", bash(cmd)).await;
        assert_eq!(held.as_deref(), Some("mode"), "{cmd}");
    }
    // A write is, however it is spelled.
    for cmd in [
        "echo KEY=1 >> .env",
        "sed -i s/a/b/ .git/config",
        "tee .claude/settings.json",
        "cp x .env.local",
        "bash -c 'echo hi > .git/hooks/pre-commit'",
        "python3 -c \"open('.env','w').write('x')\"",
        "cat <<EOF > .env\nKEY=1\nEOF",
        "find . -name x -delete -fprint .env",
    ] {
        let (call, ev) = rig.held("t2", "Bash", bash(cmd)).await;
        assert_eq!(ev["rail"], "protected_path", "{cmd}: {ev}");
        rig.answer(&ev, false, None, None).await;
        call.await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rm_r_inside_the_work_tree_or_the_temp_dir_is_not_destructive_and_anything_else_still_is() {
    let rig = rig("claude", "ask").await;
    store_task(&rig, "t-auto", Some("automatic"));
    let work = rig.work.to_string_lossy().into_owned();
    for cmd in [
        "rm -rf build".to_string(),
        "rm -rf ./dist/* target/debug".to_string(),
        format!("rm -r {work}/node_modules"),
        "rm -rf /tmp/review-1234".to_string(),
        "rm -rf $TMPDIR/review".to_string(),
        "rm -rf /tmp/review-*".to_string(),
    ] {
        let held = meets(&rig, "t-auto", "Bash", bash(&cmd)).await;
        assert_eq!(held.as_deref(), Some("mode"), "{cmd}");
    }
    for cmd in [
        "rm -rf ~",
        "rm -rf /",
        "rm -rf ..",
        "rm -rf ../other",
        "rm -rf .",
        "rm -rf /tmp",
        "rm -rf /tmp/*",
        "rm -rf $HOME/x",
        "rm -rf $(pwd)/..",
        "cd / && rm -rf build",
        "ls | xargs rm -r",
        "rm -rf build ../x",
    ] {
        let (call, ev) = rig.held("t-auto", "Bash", bash(cmd)).await;
        assert_eq!(ev["rule"]["id"], "default.destructive", "{cmd}: {ev}");
        rig.answer(&ev, false, None, None).await;
        call.await.unwrap();
    }
}
