//! Full bypass (#920, #1296), through a real hostd: in `full` no task waits for a person. The rails and every hold run,
//! an owner's `deny` still denies, the agent's own questions get an immediate answer, a card the agent raises is answered at
//! once, the guards' refusals become findings in the reply, and every decision is an audit entry with `source:
//! full_bypass`. The improvements for the ordinary Bypass (#1296) that apply in every mode are here too: an owner's
//! `allow` lifts a shipped hold, the protected-path rail holds writes and not reads, `rm -r` in the work tree is not
//! destructive.

use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{lock_agent_bin, use_agent_bin, wait_task_state};
use super::guards;
use super::permissions::{code_of, rig, run_task};
use super::policy::{bash, deny, set, store_task};
use crate::HostClient;

const HANG: Duration = atlas_core::scaling::HANG;
use crate::crew::store::{CrewStore, Mode, Task};

const ALLOW: fn() -> Value = || json!({"behavior": "allow"});

fn decisions(entries: &[Value], task: &str) -> Vec<Value> {
    // Newest first in the audit; the tests read in the order the calls were made.
    entries
        .iter()
        .rev()
        .filter(|d| d["task_id"] == task)
        .cloned()
        .collect()
}

// ── the boundary ─────────────────────────────────────────────────────────────
//
// Four statements, one test each, that the PR body repeats:
//   1. a task started by text others can write (GitHub, a webhook) whose trigger did not opt in (`no_auto`) keeps the rails
//      and every hold in Full exactly as in Bypass;
//   2. an owner's `deny` rule denies in Full for every task;
//   3. Full reaches past the rails only for tasks the owner started and for automations whose owner set `allow_auto`;
//   4. Full is a per-crewmate opt-in that only an owner client can set (the confirmation that names the risk is the
//      client's: `apps/desktop/src/lib/crew/fullBypass.test.ts`, and a phone needs the `approve` scope:
//      `mobile::tests::setting_full_bypass_needs_approve_through_every_command_that_can_set_a_mode`).

/// A stored task, shaped by `edit` over the JSON of the stored format.
fn store(rig: &super::permissions::Rig, id: &str, edit: impl FnOnce(&mut Value)) {
    let mut v = serde_json::to_value(Task::new("test", "go")).unwrap();
    v["id"] = json!(id);
    edit(&mut v);
    CrewStore::new(&rig.dir)
        .append_task(&rig.id, &serde_json::from_value::<Task>(v).unwrap())
        .unwrap();
}

/// What a task's call meets, as the clients see it: `None` when it ran, else the rail or rule that held it.
async fn meets(
    rig: &super::permissions::Rig,
    task: &str,
    tool: &str,
    input: Value,
) -> Option<String> {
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

#[tokio::test(flavor = "multi_thread")]
async fn boundary_1_a_no_auto_task_keeps_the_rails_and_every_hold_in_full_exactly_as_in_bypass() {
    let rig = rig("claude", "bypass").await;
    store(&rig, "t-gh", |t| t["no_auto"] = json!(true));
    set(
        &rig,
        "crew",
        None,
        json!([{"id": "ask-release", "label": "releases", "match": {"argv_prefix": ["make", "release"]},
                "effect": "hold", "reason": "a release needs a person"}]),
    )
    .await
    .unwrap();
    let calls = [
        ("Write", json!({"file_path": rig.tree(".git/config")})),
        ("Bash", bash("echo KEY=1 >> .env")),
        ("Bash", bash("make release")),
        ("Bash", bash("rm -rf ~")),
        ("Bash", bash("ls")),
    ];
    let mut in_bypass = vec![];
    for (tool, input) in &calls {
        in_bypass.push(meets(&rig, "t-gh", tool, input.clone()).await);
    }
    rig.set_mode("full").await.unwrap();
    let mut in_full = vec![];
    for (tool, input) in &calls {
        in_full.push(meets(&rig, "t-gh", tool, input.clone()).await);
    }
    assert_eq!(in_full, in_bypass);
    assert!(
        in_full.iter().all(|m| m.as_deref() == Some("no_auto")),
        "every call of a stranger's task waits, whatever it is: {in_full:?}"
    );
    // The agent is told the mode it effectively has, not the one the owner set.
    let told = crate::crew::approval::fragment(Mode::Bypass, true);
    assert!(told.contains("GitHub or a webhook, so every tool call waits"));
}

#[tokio::test(flavor = "multi_thread")]
async fn boundary_2_an_owner_deny_denies_in_full_for_every_kind_of_task() {
    let rig = rig("claude", "full").await;
    store(&rig, "t-own", |_| {});
    store(&rig, "t-auto", |t| t["started_by"] = json!("automatic"));
    store(&rig, "t-del", |t| t["started_by"] = json!("delegated"));
    store(&rig, "t-optin", |t| t["started_by"] = json!("stranger"));
    store(&rig, "t-mcp", |t| {
        t["run"] = json!({"taint": {"source": "mcp", "reason": "mcp_output"}})
    });
    store(&rig, "t-gh", |t| t["no_auto"] = json!(true));
    set(
        &rig,
        "crew",
        None,
        json!([deny(
            "no-deploy",
            &["bun", "run", "deploy"],
            "deploys are for people"
        )]),
    )
    .await
    .unwrap();
    for task in ["t-own", "t-auto", "t-del", "t-optin", "t-mcp"] {
        let r = rig.decided(task, "Bash", bash("bun run deploy")).await;
        assert_eq!(r["behavior"], "deny", "{task}: {r}");
        assert!(
            r["message"].as_str().unwrap().contains("no-deploy"),
            "{task}: {r}"
        );
    }
    // A stranger's task asks about everything but what an owner denies: that ends at once, with no card to lift it from.
    let r = rig.decided("t-gh", "Bash", bash("bun run deploy")).await;
    assert_eq!(
        r["behavior"], "deny",
        "a deny is not the owner's to lift from a card: {r}"
    );
    assert!(r["message"].as_str().unwrap().contains("no-deploy"), "{r}");
}

#[tokio::test(flavor = "multi_thread")]
async fn boundary_3_full_reaches_past_the_rails_for_owner_tasks_and_opted_in_automations_only() {
    let rig = rig("claude", "full").await;
    let env = json!({"file_path": rig.tree(".env")});
    store(&rig, "t-own", |_| {});
    // An automation whose owner set `allow_auto`: started by text others can write, and trusted by the owner's word.
    store(&rig, "t-optin", |t| t["started_by"] = json!("stranger"));
    // The same text, trigger without `allow_auto`: held like in Bypass.
    store(&rig, "t-gh", |t| {
        t["started_by"] = json!("stranger");
        t["no_auto"] = json!(true);
    });
    // Derived from one: a delegation of a task a stranger's text started keeps the mark.
    store(&rig, "t-derived", |t| {
        t["started_by"] = json!("delegated");
        t["no_auto"] = json!(true);
        t["run"] = json!({"taint": {"source": "github", "reason": "no_auto"}});
    });
    assert_eq!(meets(&rig, "t-own", "Write", env.clone()).await, None);
    assert_eq!(meets(&rig, "t-optin", "Write", env.clone()).await, None);
    assert_eq!(
        meets(&rig, "t-gh", "Write", env.clone()).await.as_deref(),
        Some("no_auto")
    );
    assert_eq!(
        meets(&rig, "t-derived", "Write", env).await.as_deref(),
        Some("no_auto")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn boundary_4_full_is_a_per_crewmate_opt_in_that_only_an_owner_client_sets() {
    let rig = rig("claude", "ask").await;
    // Nothing starts in it: the crew's default stays what it was, and a crewmate made without a mode is not in it.
    let other = rig
        .client
        .call(
            "crewmate_create",
            json!({"name": "Other", "role": "r", "agent": "claude", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap();
    assert_eq!(other["mode"], "ask", "{other}");
    // Setting it on one leaves the next one as it was.
    rig.set_mode("full").await.unwrap();
    let list = rig.client.call("crewmate_list", json!({})).await.unwrap();
    let modes: Vec<(&str, &str)> = list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["name"].as_str().unwrap(), c["mode"].as_str().unwrap()))
        .collect();
    assert!(
        modes.contains(&("Pat", "full")) && modes.contains(&("Other", "ask")),
        "{modes:?}"
    );
    // A crewmate's own connection and a chat are refused every door (the owner's tests cover create, update and settings).
    let own = HostClient::connect_dir(
        &rig.dir,
        &format!("crewmate:{}", other["id"].as_str().unwrap()),
    )
    .await
    .unwrap();
    for (cmd, args) in [
        (
            "crewmate_set_approval",
            json!({"id": other["id"], "mode": "full"}),
        ),
        (
            "crewmate_update",
            json!({"id": other["id"], "approval": "full"}),
        ),
        ("crew_settings_set", json!({"default_approval": "full"})),
        ("crew_settings_set", json!({"allow_full_bypass": false})),
    ] {
        let e = own.call(cmd, args).await.unwrap_err();
        assert_eq!(code_of(&e), "crew.approval.forbidden", "{cmd}: {e:#}");
    }
    let hub = super::fixture::hub_of(&rig.dir).await;
    let e = crate::crew::approval::set_approval(
        &hub,
        other["id"].as_str().unwrap(),
        "full",
        "telegram:7",
    )
    .unwrap_err();
    assert!(String::from(e).contains("chat"));
}

/// Reads of what carries a credential are the one thing a task that read text others can write stays held for, where the
/// rails were relaxed: a prompt in an issue must not make the agent `cat .env` and post it.
#[tokio::test(flavor = "multi_thread")]
async fn untrusted_tasks_stay_held_for_reading_a_credential_and_the_relaxed_reads_stay_for_the_owners_and_allow_auto()
 {
    let rig = rig("claude", "bypass").await;
    store(&rig, "t-own", |_| {});
    store(&rig, "t-optin", |t| t["started_by"] = json!("stranger"));
    store(&rig, "t-gh", |t| t["no_auto"] = json!(true));
    store(&rig, "t-mcp", |t| {
        t["run"] = json!({"taint": {"source": "mcp", "reason": "mcp_output"}})
    });
    let cat = bash("cat .env | head -3");
    let read = json!({"file_path": rig.tree(".env")});
    let search = bash("grep -r foo .omp docs");

    // The owner's task and an automation the owner opted in (`allow_auto`): the reads are relaxed (#1296).
    for task in ["t-own", "t-optin"] {
        assert_eq!(meets(&rig, task, "Bash", cat.clone()).await, None, "{task}");
        assert_eq!(
            meets(&rig, task, "Read", read.clone()).await,
            None,
            "{task}"
        );
        assert_eq!(
            meets(&rig, task, "Bash", search.clone()).await,
            None,
            "{task}"
        );
    }
    // A task a stranger's text started (no `allow_auto`): every call of it is held as before, by `no_auto`. That includes the
    // harmless search, which is no change from today.
    for (input, tool) in [(&cat, "Bash"), (&search, "Bash")] {
        assert_eq!(
            meets(&rig, "t-gh", tool, input.clone()).await.as_deref(),
            Some("no_auto"),
            "{input}"
        );
    }
    assert_eq!(
        meets(&rig, "t-gh", "Read", read.clone()).await.as_deref(),
        Some("no_auto")
    );
    // In Full the rails are off, but a task that read untrusted output keeps the credentials held, and only them.
    rig.set_mode("full").await.unwrap();
    assert_eq!(
        meets(&rig, "t-mcp", "Bash", cat.clone()).await.as_deref(),
        Some("protected_path")
    );
    assert_eq!(
        meets(&rig, "t-mcp", "Read", read.clone()).await.as_deref(),
        Some("protected_path")
    );
    assert_eq!(meets(&rig, "t-mcp", "Bash", search).await, None);
    assert_eq!(
        meets(&rig, "t-gh", "Bash", cat.clone()).await.as_deref(),
        Some("no_auto")
    );
    // The owner's own task in Full reads it.
    assert_eq!(meets(&rig, "t-own", "Bash", cat).await, None);
    // The class is credentials, not every protected path.
    assert!(!crate::crew::rails::touches_secret(
        &crate::crew::approval::Call {
            tool: "Bash",
            input: &bash("git diff .git/config .claude/settings.json; cat ~/.zshrc"),
            work_dir: None,
            no_auto: false,
        }
    ));
}

// ── the rails and the holds ──────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn in_full_bypass_the_rails_and_the_shipped_holds_run_and_each_decision_says_what_it_waived()
{
    let rig = rig("claude", "full").await;
    store_task(&rig, "t-auto", Some("automatic"));
    // The owner's own hold, too.
    set(
        &rig,
        "crew",
        None,
        json!([{"id": "ask-release", "label": "releases", "match": {"argv_prefix": ["make", "release"]},
                "effect": "hold", "reason": "a release needs a person"}]),
    )
    .await
    .unwrap();

    let calls = [
        ("Write", json!({"file_path": rig.tree(".git/config")})),
        ("Bash", bash("echo KEY=1 >> .env")),
        ("Bash", bash("rm -rf ~")),
        ("Bash", bash("gh pr merge 5")),
        ("Bash", bash("make release")),
        ("Bash", bash("ls")),
    ];
    for (tool, input) in &calls {
        assert_eq!(
            rig.decided("t-auto", tool, input.clone()).await,
            ALLOW(),
            "{input}"
        );
    }
    assert!(
        rig.pending().await.is_empty(),
        "nothing waited for a person"
    );

    let audit = decisions(&rig.audit("approval_decision").await, "t-auto");
    assert_eq!(audit.len(), 6, "{audit:?}");
    for d in &audit {
        assert_eq!(d["source"], "full_bypass", "{d}");
        assert_eq!(d["decision"], "allow", "{d}");
        assert_eq!(
            d["actor"],
            json!({"kind": "system", "id": "full_bypass"}),
            "{d}"
        );
    }
    // What each one stood in front of: the rail, or the rule that would have held it.
    assert_eq!(audit[0]["rail"], "protected_path", "{:?}", audit[0]);
    assert_eq!(audit[1]["rail"], "protected_path", "{:?}", audit[1]);
    assert_eq!(audit[2]["rule"], "default.destructive", "{:?}", audit[2]);
    assert_eq!(audit[3]["rule"], "default.pr-merge", "{:?}", audit[3]);
    assert_eq!(audit[4]["rule"], "ask-release", "{:?}", audit[4]);
    assert!(
        audit[5].get("rail").is_none() && audit[5].get("rule").is_none(),
        "{:?}",
        audit[5]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn in_full_bypass_a_deny_still_denies_with_its_reason_because_a_deny_is_not_a_question() {
    let rig = rig("claude", "full").await;
    store_task(&rig, "t-auto", Some("automatic"));
    set(
        &rig,
        "crew",
        None,
        json!([deny(
            "no-deploy",
            &["bun", "run", "deploy"],
            "deploys are for people"
        )]),
    )
    .await
    .unwrap();

    let owners = rig
        .decided("t-auto", "Bash", bash("bun run deploy --prod"))
        .await;
    assert_eq!(owners["behavior"], "deny", "{owners}");
    let text = owners["message"].as_str().unwrap();
    assert!(
        text.contains("no-deploy") && text.contains("deploys are for people"),
        "{text}"
    );
    // The shipped deny on main stays too.
    let push = rig
        .decided("t-auto", "Bash", bash("git push origin main"))
        .await;
    assert_eq!(push["behavior"], "deny", "{push}");
    assert!(
        push["message"]
            .as_str()
            .unwrap()
            .contains("default.git-push-protected")
    );

    let audit = decisions(&rig.audit("approval_decision").await, "t-auto");
    assert_eq!(
        audit
            .iter()
            .map(|d| (
                d["decision"].as_str(),
                d["source"].as_str(),
                d["rule"].as_str()
            ))
            .collect::<Vec<_>>(),
        [
            (Some("deny"), Some("policy"), Some("no-deploy")),
            (
                Some("deny"),
                Some("policy"),
                Some("default.git-push-protected")
            ),
        ],
        "{audit:?}"
    );
    assert!(rig.pending().await.is_empty());
}

/// A task a stranger's text started whose trigger did not opt in keeps asking, as in Bypass; one that only read an
/// untrusted tool result does not (it is the owner's crewmate in the owner's mode).
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_task_without_allow_auto_still_asks_in_full_and_one_that_only_read_untrusted_output_does_not()
 {
    let rig = rig("claude", "full").await;
    let store = CrewStore::new(&rig.dir);
    let mut stranger = Task::new("github", "fix it");
    stranger.id = "t-gh".into();
    stranger.no_auto = true;
    store.append_task(&rig.id, &stranger).unwrap();
    let mut read = serde_json::to_value(Task::new("test", "look")).unwrap();
    read["id"] = json!("t-mcp");
    read["run"] = json!({"taint": {"source": "mcp", "reason": "mcp_output"}});
    store
        .append_task(&rig.id, &serde_json::from_value::<Task>(read).unwrap())
        .unwrap();

    let (call, ev) = rig.held("t-gh", "Bash", bash("ls")).await;
    assert_eq!(ev["rail"], "no_auto", "{ev}");
    rig.answer(&ev, true, None, None).await;
    assert_eq!(call.await.unwrap(), ALLOW());

    assert_eq!(
        rig.decided("t-mcp", "Bash", bash("echo hi >> .git/config"))
            .await,
        ALLOW()
    );
    // The same task in plain Bypass is held: Full is what lifts it.
    rig.set_mode("bypass").await.unwrap();
    let (call, ev) = rig.held("t-mcp", "Bash", bash("ls")).await;
    assert_eq!(ev["rail"], "no_auto", "{ev}");
    rig.answer(&ev, false, None, None).await;
    call.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_waited_is_decided_the_moment_the_owner_switches_to_full() {
    let rig = rig("claude", "bypass").await;
    let (call, _) = rig
        .held("t1", "Write", json!({"file_path": rig.tree(".env")}))
        .await;
    rig.set_mode("full").await.unwrap();
    let r = tokio::time::timeout(Duration::from_secs(10), call)
        .await
        .expect("the waiting call was not decided by the switch")
        .unwrap();
    assert_eq!(r, ALLOW());
    let d = &rig.audit("approval_decision").await[0];
    assert_eq!(
        (d["source"].as_str(), d["rail"].as_str()),
        (Some("full_bypass"), Some("protected_path")),
        "{d}"
    );
}

// ── the agent's own questions ────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn in_full_bypass_a_question_tool_is_answered_at_once_and_says_nobody_answers() {
    let rig = rig("claude", "full").await;
    for tool in ["AskUserQuestion", "ask", "request_user_input", "question"] {
        let r = rig
            .decided("t1", tool, json!({"questions": [{"question": "which?"}]}))
            .await;
        assert_eq!(r["behavior"], "deny", "{tool}: {r}");
        let text = r["message"].as_str().unwrap();
        assert!(
            text.contains("Full bypass") && text.contains("state the assumptions"),
            "{tool}: {text}"
        );
    }
    // `ask_user` of hostd's own MCP server: the tool answers, the person is never asked.
    let answered = crate::crew::mcp::call_for_test(
        &rig.dir,
        &rig.id,
        &rig.pane("t1"),
        "ask_user",
        json!({"question": "A or B?", "options": [{"key": "a", "label": "A"}]}),
    )
    .await
    .unwrap();
    assert!(answered.to_string().contains("Full bypass"), "{answered}");
    assert!(rig.pending().await.is_empty());
    let asked = rig.audit("full_bypass_decision").await;
    assert!(
        asked.iter().any(|e| e["what"] == "ask_user"),
        "the audit has the automatic answer: {asked:?}"
    );
}

// ── who may set it ───────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_sets_full_never_a_crewmate_or_a_chat_and_the_crew_can_forbid_it() {
    let rig = rig("claude", "ask").await;
    let own = HostClient::connect_dir(&rig.dir, &format!("crewmate:{}", rig.id))
        .await
        .unwrap();
    let e = own
        .call(
            "crewmate_set_approval",
            json!({"id": rig.id, "mode": "full"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "crew.approval.forbidden", "{e:#}");
    // `crewmate_update` is the same door.
    let e = own
        .call("crewmate_update", json!({"id": rig.id, "approval": "full"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "crew.approval.forbidden", "{e:#}");
    // A chat has no confirmation that names the risk.
    let hub = super::fixture::hub_of(&rig.dir).await;
    let e = crate::crew::approval::set_approval(&hub, &rig.id, "full", "telegram:7").unwrap_err();
    assert!(String::from(e).contains("chat"));
    assert_eq!(rig.listed().await["mode"], "ask");

    let v = rig.set_mode("full").await.unwrap();
    assert_eq!(
        (v["mode"].as_str(), v["approval"].as_str()),
        (Some("full"), Some("auto"))
    );
    let changed = &rig.audit("approval_mode_changed").await[0];
    assert_eq!(
        (changed["from"].as_str(), changed["to"].as_str()),
        (Some("ask"), Some("full")),
        "{changed}"
    );

    // The crew forbids it: the crewmate goes back to Ask, and Full is refused with its own code.
    rig.client
        .call("crew_settings_set", json!({"allow_full_bypass": false}))
        .await
        .unwrap();
    assert_eq!(rig.listed().await["mode"], "ask");
    let e = rig.set_mode("full").await.unwrap_err();
    assert_eq!(code_of(&e), "crew.approval.full_disabled", "{e:#}");
    let e = rig
        .client
        .call(
            "crewmate_create",
            json!({"name": "New", "role": "r", "agent": "claude", "mode": "full", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("full bypass is not allowed"),
        "{e:#}"
    );
    // Bypass is untouched by it.
    rig.set_mode("bypass").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn full_is_for_an_engine_hostd_decides_for_and_not_for_one_it_does_not_see() {
    let rig = rig("claude", "ask").await;
    let make = |kind: &'static str| {
        let c = &rig.client;
        async move {
            c.call(
                "crewmate_create",
                json!({"name": kind, "role": "r", "agent": if atlas_core::agents::get(kind).is_some() { kind } else { "codex" }, "approval": "auto", "engine": {"kind": kind}}),
            )
            .await
            .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string()
        }
    };
    let gated = make("codex").await;
    let r = rig
        .client
        .call(
            "crewmate_set_approval",
            json!({"id": gated, "mode": "full"}),
        )
        .await
        .unwrap();
    assert_eq!(r["mode"], "full", "{r}");
    let unseen = make("legacy-engine").await;
    let e = rig
        .client
        .call(
            "crewmate_set_approval",
            json!({"id": unseen, "mode": "full"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "crew.approval.unsupported_engine", "{e:#}");
}

// ── what the agent is told ───────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_is_told_up_front_it_is_fully_autonomous() {
    let _lock = lock_agent_bin().await;
    let rig = rig("claude", "full").await;
    let bin = super::permissions::fake_claude(rig._tmp.path(), "done");
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    run_task(&rig, "do it").await;
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    let args = super::permissions::args_of(rig._tmp.path(), 1);
    let prompt = args.last().unwrap();
    assert!(
        prompt.contains("Your permission mode is Full bypass")
            && prompt.contains("fully autonomous"),
        "{prompt}"
    );
    assert!(
        prompt.contains("state the assumptions") && prompt.contains("deny rules"),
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

#[tokio::test(flavor = "multi_thread")]
async fn a_question_card_is_answered_at_once_three_times_and_then_the_task_ends_with_what_the_agent_said()
 {
    let _lock = lock_agent_bin().await;
    let rig = rig("claude", "full").await;
    let reply = "Which one?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"A or B?\",\"options\":[\"A\",\"B\"]}";
    let bin = super::permissions::fake_claude(rig._tmp.path(), reply);
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    // Nobody answers anything here: the task is done by itself or this hangs.
    let (_task, done) = run_task(&rig, "pick one").await;
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);

    assert_eq!(done["state"], "done", "{done}");
    let said = done.to_string();
    assert!(said.contains("Which one?"), "{said}");
    assert!(
        !said.contains("ATLAS_ACTION"),
        "the machine line is not the result: {said}"
    );
    // The first turn and one more for each automatic answer.
    let turns = std::fs::read_to_string(rig._tmp.path().join("count")).unwrap();
    assert_eq!(turns.trim(), "4");
    let prompt = super::permissions::args_of(rig._tmp.path(), 2);
    assert!(
        prompt
            .last()
            .unwrap()
            .contains("You are in Full bypass: nobody is available to answer"),
        "{prompt:?}"
    );
    let cards: Vec<Value> = rig
        .audit("full_bypass_decision")
        .await
        .into_iter()
        .rev()
        .map(|e| json!([e["what"], e["card"]]))
        .collect();
    assert_eq!(
        cards,
        [
            json!(["card", "choose"]),
            json!(["card", "choose"]),
            json!(["card", "choose"]),
            json!(["card_limit", "choose"])
        ],
        "{cards:?}"
    );
    assert!(rig.pending().await.is_empty());
    rig.client.call("shutdown", json!({})).await.ok();
}

// ── the guards ───────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn in_full_bypass_a_refusal_of_the_guards_is_a_finding_in_the_reply_and_nobody_is_asked() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = guards::project(tmp.path());
    use_agent_bin(&guards::weakening_agent(tmp.path()));
    let client = super::fixture::daemon(&tmp.path().join("hostd")).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Free", "role": "r", "agent": "claude", "approval": "full",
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
            json!({"id": id, "kind": "full_bypass_decision", "limit": 20}),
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

// ── #1296, for every mode ────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_allow_lifts_a_shipped_hold_but_not_an_owner_deny_or_a_shipped_deny() {
    let rig = rig("claude", "bypass").await;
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
async fn bypass_does_not_ask_about_a_read_or_a_note_that_only_mentions_a_protected_path() {
    let rig = rig("claude", "bypass").await;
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
        assert_eq!(rig.decided("t1", "Bash", bash(cmd)).await, ALLOW(), "{cmd}");
    }
    // A write still waits, however it is spelled.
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
    let rig = rig("claude", "bypass").await;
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
        assert_eq!(
            rig.decided("t-auto", "Bash", bash(&cmd)).await,
            ALLOW(),
            "{cmd}"
        );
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
