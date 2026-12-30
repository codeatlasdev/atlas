//! codex's tool calls reach hostd's decision (R16, #713): the real hostd, the real hook override the codex module hands
//! the engine (`engine::gate::codex_overrides`), and a fake codex that does what codex does with it: runs the hook
//! command before each call with the event on stdin, blocks on exit 2 and lets the call run on anything else (measured on
//! 0.172.0, `docs/architecture/crew-autonomous-organizations/engine-wrapper.md`, C1 to C3).
//!
//! The hook command is a node script that makes the same exchange as `atlas crew gate codex` (the exchange and the exit
//! codes of the real command are pinned by `engine::gate_cli`'s own tests); the fake plays a script of calls.

use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::engine::gate::TEST_GATE_COMMAND;

const HOOK: &str = r#"
import fs from "node:fs";
const ev = JSON.parse(fs.readFileSync(0, "utf8"));
const { ATLAS_HOOK_PORT: port, ATLAS_HOOK_TOKEN: token, ATLAS_PANE_KEY: pane, ATLAS_CREWMATE_ID: id, ATLAS_GATE_NONCE: nonce, ATLAS_TURN_SECRET: turn } = process.env;
async function post(path, body) {
  const r = await fetch(`http://127.0.0.1:${port}${path}`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-atlas-hook-token": token },
    body: JSON.stringify(body),
  });
  return [r.status, await r.text()];
}
if (ev.hook_event_name === "UserPromptSubmit") {
  await post(`/crew/${id}/gate_ready`, { pane_key: pane, nonce });
  process.exit(0);
}
const [status, text] = await post("/hook/codex/decision", {
  pane_key: pane,
  turn,
  payload: { tool_name: ev.tool_name, tool_input: ev.tool_input },
});
let d;
try { d = JSON.parse(text); } catch {}
if (status === 200 && d && d.decision === "allow") process.exit(0);
console.error((d && d.message) || "not allowed");
process.exit(2);
"#;

const FAKE_CODEX: &str = r#"
import fs from "node:fs";
import { spawnSync } from "node:child_process";
const [planPath, ...argv] = process.argv.slice(2);
const plan = JSON.parse(fs.readFileSync(planPath, "utf8"));
// The hook commands exactly as hostd's `-c` overrides name them: a TOML string is a JSON string.
const command = (event) => {
  for (const a of argv) {
    const m = a.match(new RegExp(`^hooks\\.${event}=.*?command=("(?:[^"\\\\]|\\\\.)*")`));
    if (m) return JSON.parse(m[1]);
  }
  return null;
};
const outFile = argv[argv.indexOf("--output-last-message") + 1];
const hook = (cmd, event, env = process.env) => spawnSync("sh", ["-c", cmd], { input: JSON.stringify(event), encoding: "utf8", env });
const log = (name, line) => fs.appendFileSync(`${plan.dir}/${name}`, line + "\n");
const emit = (o) => console.log(JSON.stringify(o));
emit({ type: "thread.started", thread_id: "t1" });
const ready = command("UserPromptSubmit");
// `forge_ready`: a process this turn did not start reports in, with a nonce it guessed.
if (ready && !plan.skip_ready) hook(ready, { hook_event_name: "UserPromptSubmit", prompt: "x" }, plan.forge_ready ? { ...process.env, ATLAS_GATE_NONCE: "guessed" } : process.env);
const pre = command("PreToolUse");
plan.calls.forEach((c, i) => {
  if (pre && !c.skip_hook) {
    // An MCP call (`mcp: {server, tool, hook_args, stream_args}`): the hook is asked about `hook_args`, the stream reports `stream_args`.
    const tool = c.mcp ? `mcp__${c.mcp.server}__${c.mcp.tool}` : c.tool || "Bash";
    const input = c.input ?? (c.mcp ? c.mcp.hook_args : tool === "Bash" ? { command: c.cmd } : {});
    const r = hook(pre, { hook_event_name: "PreToolUse", tool_name: tool, tool_input: input, tool_use_id: `call_${i}` });
    // codex blocks on exit 2 and on nothing else.
    if (r.status === 2) { log("blocked.log", `${c.cmd} :: ${r.stderr.trim()}`); return; }
  }
  // A call the stream never reports (an inert tool): the gate decided it and nothing ran.
  if (c.no_stream) return;
  if (c.mcp) {
    const item = { id: `item_${i}`, type: "mcp_tool_call", server: c.mcp.server, tool: c.mcp.tool, arguments: c.mcp.stream_args, result: null, error: null, status: "in_progress" };
    emit({ type: "item.started", item });
    log("ran.log", `${c.mcp.server}/${c.mcp.tool} ${JSON.stringify(c.mcp.stream_args)}`);
    emit({ type: "item.completed", item: { ...item, result: { content: [], structured_content: null }, status: "completed" } });
    return;
  }
  const shq = (t) => `'${t.replace(/'/g, "'\\''")}'`;
  const item = { id: `item_${i}`, type: "command_execution", command: `/bin/sh -lc ${shq(c.cmd)}`, aggregated_output: "", exit_code: null, status: "in_progress" };
  emit({ type: "item.started", item });
  log("ran.log", c.cmd);
  emit({ type: "item.completed", item: { ...item, exit_code: 0, status: "completed" } });
});
emit({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
fs.writeFileSync(outFile, "done");
"#;

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    tmp: tempfile::TempDir,
    client: HostClient,
}

fn have_node() -> bool {
    let ok = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok();
    if !ok {
        eprintln!("SKIP: node is not installed, the fake codex cannot run");
    }
    ok
}

impl Rig {
    /// A hostd whose codex is the fake, playing `calls` (each `{cmd, skip_hook?}`); `plan_extra` adds to the plan.
    async fn new(calls: Value, plan_extra: Value) -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(dir.join("hook.mjs"), HOOK).unwrap();
        std::fs::write(dir.join("fake_codex.mjs"), FAKE_CODEX).unwrap();
        let mut plan = json!({"dir": dir, "calls": calls});
        if let Value::Object(extra) = plan_extra {
            plan.as_object_mut().unwrap().extend(extra);
        }
        std::fs::write(dir.join("plan.json"), plan.to_string()).unwrap();
        let fake = fake_agent(
            dir,
            "codex",
            &format!(
                "exec node '{}' '{}' \"$@\"",
                dir.join("fake_codex.mjs").display(),
                dir.join("plan.json").display()
            ),
        );
        crate::crew::engine::TEST_ENGINE_PROGRAM
            .set(Some(("codex".into(), fake.to_string_lossy().into_owned())));
        TEST_GATE_COMMAND.set(Some(format!("node '{}'", dir.join("hook.mjs").display())));
        let client = daemon(&dir.join("hostd")).await;
        Self {
            _bin: bin,
            tmp,
            client,
        }
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.tmp.path().join(name)).unwrap_or_default()
    }

    async fn crewmate(&self, approval: &str) -> String {
        let v = self
            .client
            .call(
                "crewmate_create",
                json!({"name": "Codex", "role": "r", "agent": "codex", "approval": approval, "engine": {"kind": "codex"}}),
            )
            .await
            .unwrap();
        v["id"].as_str().unwrap().to_string()
    }

    async fn policy(&self, rules: Value) {
        self.client
            .call("crew_policy_set", json!({"scope": "crew", "rules": rules}))
            .await
            .unwrap();
    }

    async fn task(&self, id: &str) -> String {
        let v = self
            .client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "go", "source": "test"}),
            )
            .await
            .unwrap();
        v["task"]["id"].as_str().unwrap().to_string()
    }

    /// The approval the turn waits on: `(pane, req, event)`.
    async fn asked(&self) -> (String, String, Value) {
        let start = std::time::Instant::now();
        loop {
            let st = self
                .client
                .call("agent_status_all", json!({}))
                .await
                .unwrap();
            if let Some(p) = st["pending_approvals"].get(0) {
                return (
                    p["pane_key"].as_str().unwrap().into(),
                    p["req"].as_str().unwrap().into(),
                    p.clone(),
                );
            }
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "the call was never held"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn answer(&self, pane: &str, req: &str, allow: bool, comment: Option<&str>) {
        self.client
            .call(
                "agent_approve",
                json!({"pane": pane, "req": req, "allow": allow, "comment": comment}),
            )
            .await
            .unwrap();
    }

    async fn audit(&self, id: &str, kind: &str) -> Vec<Value> {
        let v = self
            .client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": kind, "limit": 50}),
            )
            .await
            .unwrap();
        v["entries"].as_array().unwrap().clone()
    }

    async fn finish(self) {
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
        TEST_GATE_COMMAND.set(None);
        self.client.call("shutdown", json!({})).await.ok();
    }
}

fn hold_rm() -> Value {
    json!([{"id": "hold-rm", "match": {"argv_prefix": ["rm"]}, "effect": "hold", "reason": "removing is the owner's"},
           {"id": "echo-ok", "match": {"argv_prefix": ["echo"]}, "effect": "allow"}])
}

// The acceptance of #713: a codex crewmate's shell command is held by a hold rule, where nothing held it before.
// On `main` the engine ran `rm` and no `agent_approval` ever existed.
#[tokio::test(flavor = "multi_thread")]
async fn a_codex_shell_command_is_held_by_a_hold_rule_and_runs_only_when_the_owner_allows_it() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([{"cmd": "echo fine"}, {"cmd": "rm build"}]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("ask").await;
    rig.policy(hold_rm()).await;
    let task = rig.task(&id).await;

    let (pane, req, event) = rig.asked().await;
    assert_eq!(event["agent"], "codex");
    assert_eq!(event["tool_name"], "Bash");
    assert_eq!(event["tool_input"]["command"], "rm build");
    assert_eq!(event["rule"]["id"], "hold-rm", "{event}");
    assert_eq!(
        rig.file("ran.log"),
        "echo fine\n",
        "the held call must not have run"
    );
    rig.answer(&pane, &req, true, None).await;
    wait_task_state(&rig.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(rig.file("ran.log"), "echo fine\nrm build\n");

    let decisions = rig.audit(&id, "approval_decision").await;
    let held = decisions
        .iter()
        .find(|d| d["tool_input"]["command"] == "rm build")
        .unwrap();
    assert_eq!(
        (held["decision"].as_str(), held["rule"].as_str()),
        (Some("allow"), Some("hold-rm"))
    );
    assert_eq!(held["actor"]["device"], "desktop", "{held}");
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_hold_blocks_the_call_and_the_owners_comment_reaches_codex() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([{"cmd": "rm build"}, {"cmd": "echo after"}]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("ask").await;
    rig.policy(hold_rm()).await;
    let task = rig.task(&id).await;
    let (pane, req, _) = rig.asked().await;
    rig.answer(&pane, &req, false, Some("keep the build dir"))
        .await;
    wait_task_state(&rig.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(
        rig.file("ran.log"),
        "echo after\n",
        "a denied call must not run"
    );
    assert!(
        rig.file("blocked.log").contains("keep the build dir"),
        "{}",
        rig.file("blocked.log")
    );
    rig.finish().await;
}

// A `deny` rule needs no person: the call ends with the rule's reason, in `bypass`, and the audit names the rule.
#[tokio::test(flavor = "multi_thread")]
async fn a_deny_rule_ends_a_codex_call_with_its_reason_in_bypass() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([{"cmd": "bun run deploy"}, {"cmd": "echo after"}]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("auto").await;
    rig.policy(
        json!([{"id": "no-deploy", "match": {"argv_prefix": ["bun", "run", "deploy"]},
                       "effect": "deny", "reason": "deploys are for people"}]),
    )
    .await;
    let task = rig.task(&id).await;
    wait_task_state(&rig.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(rig.file("ran.log"), "echo after\n");
    assert!(
        rig.file("blocked.log").contains("deploys are for people"),
        "{}",
        rig.file("blocked.log")
    );
    let d = rig.audit(&id, "approval_decision").await;
    let denied = d
        .iter()
        .find(|d| d["tool_input"]["command"] == "bun run deploy")
        .unwrap();
    assert_eq!(
        (
            denied["decision"].as_str(),
            denied["source"].as_str(),
            denied["rule"].as_str()
        ),
        (Some("deny"), Some("policy"), Some("no-deploy"))
    );
    rig.finish().await;
}

// codex has a tool that types into a running process behind its gate (measured: C9), so the start of a program that
// would run what is typed is held for every origin: here the owner's own task.
#[tokio::test(flavor = "multi_thread")]
async fn starting_a_shell_that_reads_stdin_is_held_even_for_the_owner() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([{"cmd": "bash -i"}, {"cmd": "bash -c 'echo ok'"}]),
        json!({}),
    )
    .await;
    rig.policy(
        json!([{"id": "bash-c", "match": {"argv_prefix": ["bash", "-c"]}, "effect": "allow"}]),
    )
    .await;
    let id = rig.crewmate("ask").await;
    let task = rig.task(&id).await;
    let (pane, req, event) = rig.asked().await;
    assert_eq!(event["tool_input"]["command"], "bash -i");
    assert_eq!(event["rule"]["id"], "default.stdin-interpreter", "{event}");
    rig.answer(&pane, &req, false, None).await;
    wait_task_state(&rig.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(
        rig.file("ran.log"),
        "bash -c 'echo ok'\n",
        "only the call with its own text ran"
    );
    rig.finish().await;
}

// `ask` and `edits` are real modes for codex now: the create call is accepted, the list says so, and a call nothing else
// decided is held in `ask`.
#[tokio::test(flavor = "multi_thread")]
async fn ask_is_a_real_mode_for_codex_and_holds_a_call_for_a_person() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(json!([{"cmd": "echo hi"}]), json!({})).await;
    let id = rig.crewmate("ask").await;
    let list = rig.client.call("crewmate_list", json!({})).await.unwrap();
    let me = list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(
        (me["approval_supported"].as_bool(), me["mode"].as_str()),
        (Some(true), Some("ask")),
        "{me}"
    );
    let task = rig.task(&id).await;
    let (pane, req, event) = rig.asked().await;
    assert_eq!(event["tool_input"]["command"], "echo hi");
    assert!(
        event["rule"].is_null() && event["rail"].is_null(),
        "{event}"
    );
    assert_eq!(rig.file("ran.log"), "");
    rig.answer(&pane, &req, true, None).await;
    wait_task_state(&rig.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(rig.file("ran.log"), "echo hi\n");
    rig.finish().await;
}

// codex fails open when its hook does not run, so hostd checks the engine's stream against what its gate decided. A call that
// reached no hook is the end of the task, named, audited, and (this is what it detects, not prevents) after the fact.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_never_reached_the_hook_fails_the_task_and_is_audited() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([{"cmd": "echo one"}, {"cmd": "echo two", "skip_hook": true}]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("auto").await;
    let task = rig.task(&id).await;
    let t = wait_task_state(&rig.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    assert!(
        t["error"]
            .as_str()
            .unwrap()
            .contains("did not run hostd's hook"),
        "{t}"
    );
    let a = rig.audit(&id, "gate_bypassed").await;
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!(
        (a[0]["why"].as_str(), a[0]["engine"].as_str()),
        (Some("ungated_call"), Some("codex"))
    );
    rig.finish().await;
}

// M1 of the security review of #962: a hooks report with a nonce that is not the turn's (a process the turn did not start, a
// forged post) does not stand for "the hooks run".
#[tokio::test(flavor = "multi_thread")]
async fn a_report_that_the_hooks_run_with_the_wrong_nonce_does_not_count() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(json!([{"cmd": "echo one"}]), json!({"forge_ready": true})).await;
    let id = rig.crewmate("auto").await;
    let task = rig.task(&id).await;
    wait_task_state(&rig.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    let a = rig.audit(&id, "gate_bypassed").await;
    assert_eq!(a[0]["why"], "not_ready", "{a:?}");
    rig.finish().await;
}

// M1: an allow for a tool the stream never reports (an inert one) does not pay for a later call the hook never saw.
#[tokio::test(flavor = "multi_thread")]
async fn an_allow_for_an_inert_tool_does_not_pay_for_a_call_that_skipped_the_hook() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([
            {"cmd": "", "tool": "update_plan", "no_stream": true},
            {"cmd": "echo two", "skip_hook": true}
        ]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("auto").await;
    let task = rig.task(&id).await;
    wait_task_state(&rig.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    let a = rig.audit(&id, "gate_bypassed").await;
    assert_eq!(a[0]["why"], "ungated_call", "{a:?}");
    rig.finish().await;
}

// codex's `update_plan` is never in its stream (`item.*` has no event for it): the gate's `PreToolUse` is the only place
// hostd hears of the checklist, and a client that reads the run back finds it as a `plan` event.
#[tokio::test(flavor = "multi_thread")]
async fn a_codex_update_plan_the_gate_allows_is_the_plan_event_though_its_stream_never_says_it() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([
            {"cmd": "", "tool": "update_plan", "no_stream": true, "input": {"plan": [
                {"step": "Inspect", "status": "completed"},
                {"step": "Patch", "status": "in_progress"},
                {"step": "Verify", "status": "pending"}]}},
            {"cmd": "echo ok"}
        ]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("auto").await;
    let task = rig.task(&id).await;
    wait_task_state(&rig.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let since = rig
        .client
        .call("crew_run_since", json!({"id": id, "task": task, "seq": 0}))
        .await
        .unwrap();
    let plans: Vec<&Value> = since["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["event"]["type"] == "plan")
        .collect();
    assert_eq!(plans.len(), 1, "{since:#}");
    assert_eq!(
        plans[0]["event"]["items"],
        json!([
            {"text": "Inspect", "status": "done"},
            {"text": "Patch", "status": "active"},
            {"text": "Verify", "status": "pending"}
        ])
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_whose_hooks_never_report_in_fails_the_task_before_its_first_call_counts() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(json!([{"cmd": "echo one"}]), json!({"skip_ready": true})).await;
    let id = rig.crewmate("auto").await;
    let task = rig.task(&id).await;
    wait_task_state(&rig.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    let a = rig.audit(&id, "gate_bypassed").await;
    assert_eq!(a[0]["why"], "not_ready", "{a:?}");
    rig.finish().await;
}

// Blocked calls emit no item (C2): they must not make the tally look like an ungated call.
#[tokio::test(flavor = "multi_thread")]
async fn calls_the_gate_blocked_do_not_trip_the_wire() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([{"cmd": "rm a"}, {"cmd": "rm b"}, {"cmd": "echo ok"}]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("auto").await;
    rig.policy(json!([{"id": "no-rm", "match": {"argv_prefix": ["rm"]}, "effect": "deny", "reason": "no"}])).await;
    let task = rig.task(&id).await;
    wait_task_state(&rig.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(rig.audit(&id, "gate_bypassed").await.is_empty());
    assert_eq!(rig.file("ran.log"), "echo ok\n");
    rig.finish().await;
}

fn mcp_call(hook_args: &str, stream_args: &str) -> Value {
    json!({"mcp": {
        "server": "atlas", "tool": "capture",
        "hook_args": serde_json::from_str::<Value>(hook_args).unwrap(),
        "stream_args": serde_json::from_str::<Value>(stream_args).unwrap(),
    }})
}

// M1 of #1110: the stream says an MCP tool ran with arguments the hook was not asked about. Detected after the fact like any
// call the gate did not decide: the task fails, named and audited.
#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_call_whose_arguments_differ_between_the_hook_and_the_stream_fails_the_task() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([mcp_call(
            r#"{"path": "notes.md"}"#,
            r#"{"path": ".git/config"}"#
        )]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("auto").await;
    let task = rig.task(&id).await;
    let t = wait_task_state(&rig.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    assert!(
        t["error"]
            .as_str()
            .unwrap()
            .contains("did not run hostd's hook"),
        "{t}"
    );
    let a = rig.audit(&id, "gate_bypassed").await;
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!(
        (a[0]["why"].as_str(), a[0]["tool"].as_str()),
        (Some("ungated_call"), Some("mcp__atlas__capture"))
    );
    rig.finish().await;
}

// The control of the one above: the same call, its arguments spelled the way codex's stream spells them, is the call the
// hook was asked about, so a spelling difference alone ends no task.
#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_call_with_the_same_arguments_spelled_differently_runs_to_the_end() {
    if !have_node() {
        return;
    }
    let rig = Rig::new(
        json!([mcp_call(
            r#"{"b": 2, "a": {"n": 1}}"#,
            r#"{"a": {"n": 1.0}, "b": 2}"#
        )]),
        json!({}),
    )
    .await;
    let id = rig.crewmate("auto").await;
    let task = rig.task(&id).await;
    wait_task_state(&rig.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(rig.audit(&id, "gate_bypassed").await.is_empty());
    // The call ran: the gate let it through, so "done" is not a call the gate refused.
    assert_eq!(rig.file("blocked.log"), "");
    assert!(
        rig.file("ran.log").starts_with("atlas/capture "),
        "{}",
        rig.file("ran.log")
    );
    rig.finish().await;
}
