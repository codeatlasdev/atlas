//! The capability registry (R7, #704) through a real hostd: an owner-added MCP server is reachable, one nobody
//! registered or granted is refused in every mode, a revoked tool of hostd's own server is refused at its route, the
//! owner alone writes the registry, and a result of an external tool taints the task. Calls cross the real MCP
//! `approve` tool of claude; the owner's commands go in as the clients send them.

use serde_json::{Value, json};

use super::permissions::{Rig, code_of, rig};
use crate::HostClient;
use crate::crew::store::{CrewStore, Task};

fn store_task(rig: &Rig, id: &str, started_by: Option<&str>) {
    let mut v = serde_json::to_value(Task::new("test", "do it")).unwrap();
    v["id"] = json!(id);
    if let Some(origin) = started_by {
        v["started_by"] = json!(origin);
    }
    let task: Task = serde_json::from_value(v).unwrap();
    CrewStore::new(&rig.dir)
        .append_task(&rig.id, &task)
        .unwrap();
}

fn server(name: &str, tools: Value, trusted: bool) -> Value {
    json!({"version": 1, "name": name, "label": name, "transport": "stdio",
           "command": "/usr/bin/python3", "args": ["srv.py"], "tools": tools, "trusted_output": trusted})
}

pub(super) async fn add_server(rig: &Rig, name: &str, tools: Value, trusted: bool) {
    rig.client
        .call(
            "capability_server_set",
            json!({"definition": server(name, tools, trusted)}),
        )
        .await
        .unwrap();
}

pub(super) async fn grant(rig: &Rig, entries: Value) -> anyhow::Result<Value> {
    rig.client
        .call(
            "crewmate_capability_set",
            json!({"id": rig.id, "set": entries}),
        )
        .await
}

pub(super) fn allow(id: &str, server: &str) -> Value {
    json!({"id": id, "effect": "allow", "server": server})
}

async fn tool(rig: &Rig, name: &str) -> Result<Value, String> {
    crate::crew::mcp::call_for_test(&rig.dir, &rig.id, &rig.pane("t1"), name, json!({})).await
}

fn task_of(rig: &Rig, id: &str) -> Task {
    CrewStore::new(&rig.dir).task(&rig.id, id).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_added_server_is_reachable_once_granted_and_refused_before() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t1", None);
    add_server(
        &rig,
        "my-lin",
        json!({"get_issue": {"class": "read"}}),
        true,
    )
    .await;

    // Registered and not granted: refused, in bypass, with the reason the agent reads.
    let reply = rig.decided("t1", "mcp__my-lin__get_issue", json!({})).await;
    assert_eq!(reply["behavior"], "deny", "{reply}");
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .contains("capability.not-granted"),
        "{reply}"
    );

    grant(&rig, json!([allow("a", "my-lin")])).await.unwrap();
    assert_eq!(
        rig.decided("t1", "mcp__my-lin__get_issue", json!({})).await,
        json!({"behavior": "allow"})
    );
    // A tool of another server is still not granted.
    store_task(&rig, "t2", None);
    add_server(&rig, "other", json!({}), true).await;
    let reply = rig.decided("t2", "mcp__other__x", json!({})).await;
    assert_eq!(reply["behavior"], "deny", "{reply}");
}

// R16 (#962): codex and opencode reach hostd's decision through their gate (`POST /hook/<agent>/decision`, the route
// `atlas crew gate` posts to), not through claude's `approve`. The registry is enforced in the same `decide`: a tool of
// a server nobody registered or granted is denied there, in bypass, and a grant is what lets it through.
#[tokio::test(flavor = "multi_thread")]
async fn the_gate_of_codex_and_opencode_denies_a_tool_nobody_granted_and_a_grant_lets_it_through() {
    for agent in ["codex", "opencode"] {
        let rig = rig(agent, "bypass").await;
        store_task(&rig, "t1", None);
        add_server(
            &rig,
            "my-lin",
            json!({"get_issue": {"class": "read"}}),
            true,
        )
        .await;
        let gate = |tool: &'static str| {
            let (dir, id, pane) = (rig.dir.clone(), rig.id.clone(), rig.pane("t1"));
            async move {
                let reply = crate::crew::mcp::post_for_test(
                    &dir,
                    &id,
                    &format!("/hook/{agent}/decision"),
                    &json!({"pane_key": pane, "payload": {"tool_name": tool, "tool_input": {}}}),
                )
                .await
                .unwrap();
                serde_json::from_str::<Value>(&reply).unwrap()
            }
        };
        for tool in ["mcp__ghost__x", "mcp__my-lin__get_issue"] {
            let reply = gate(tool).await;
            assert_eq!(reply["decision"], "deny", "{agent} {tool}: {reply}");
            assert!(
                reply["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("capability."),
                "{agent} {tool}: {reply}"
            );
        }
        grant(&rig, json!([allow("a", "my-lin")])).await.unwrap();
        let reply = gate("mcp__my-lin__get_issue").await;
        assert_eq!(reply["decision"], "allow", "{agent}: {reply}");
        let reply = gate("mcp__ghost__x").await;
        assert_eq!(reply["decision"], "deny", "{agent}: {reply}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_nobody_registered_is_denied_in_every_mode_whatever_a_policy_allows() {
    for mode in ["ask", "edits", "bypass"] {
        let rig = rig("claude", mode).await;
        store_task(&rig, "t1", None);
        rig.client
            .call(
                "crew_policy_set",
                json!({"scope": "crew", "rules": [{"id": "allow-all-mcp", "match": {"tool": "mcp__*"}, "effect": "allow"}]}),
            )
            .await
            .unwrap();
        for name in ["mcp__ghost__x", "mcp__nothing", "mcp____x"] {
            let reply = rig.decided("t1", name, json!({})).await;
            assert_eq!(reply["behavior"], "deny", "{mode} {name}: {reply}");
            assert!(
                reply["message"]
                    .as_str()
                    .unwrap()
                    .contains("capability.unregistered"),
                "{mode} {name}: {reply}"
            );
        }
        let denied: Vec<Value> = rig
            .audit("approval_decision")
            .await
            .into_iter()
            .filter(|d| d["rule"] == "capability.unregistered")
            .collect();
        assert_eq!(denied.len(), 3, "{denied:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unattended_task_waits_for_a_person_before_an_external_call_and_a_read_tool_runs() {
    let rig = rig("claude", "ask").await;
    add_server(
        &rig,
        "my-lin",
        json!({"get_issue": {"class": "read"}}),
        true,
    )
    .await;
    grant(&rig, json!([allow("a", "my-lin")])).await.unwrap();
    for origin in ["automatic", "delegated", "stranger"] {
        let task = format!("t-{origin}");
        store_task(&rig, &task, Some(origin));
        let (call, ev) = rig.held(&task, "mcp__my-lin__get_issue", json!({})).await;
        assert!(ev["rule"].is_null(), "{origin}: only the mode asks: {ev}");
        rig.answer(&ev, false, None, None).await;
        call.await.unwrap();
        let (call, ev) = rig
            .held(&task, "mcp__my-lin__create_issue", json!({}))
            .await;
        assert_eq!(
            ev["rule"]["id"], "capability.external-hold",
            "{origin} {ev}"
        );
        rig.answer(&ev, false, None, Some("no")).await;
        assert_eq!(call.await.unwrap()["behavior"], "deny");
    }
    // A policy `allow` does not lift the hold.
    rig.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [{"id": "allow-lin", "match": {"tool": "mcp__my-lin__*"}, "effect": "allow"}]}),
        )
        .await
        .unwrap();
    let (call, ev) = rig
        .held("t-automatic", "mcp__my-lin__create_issue", json!({"x": 1}))
        .await;
    assert_eq!(ev["rule"]["id"], "capability.external-hold", "{ev}");
    rig.answer(&ev, false, None, None).await;
    let _ = call.await;
    // In Bypass nobody is asked, whoever started the task.
    rig.set_mode("bypass").await.unwrap();
    assert_eq!(
        rig.decided("t-stranger", "mcp__my-lin__create_issue", json!({"x": 2}))
            .await,
        json!({"behavior": "allow"})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deny_at_the_crew_cannot_be_lifted_by_the_crewmates_own_grant() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t1", None);
    add_server(&rig, "my-lin", json!({}), true).await;
    rig.client
        .call(
            "capability_set",
            json!({"scope": "crew", "set": [{"id": "no-lin", "effect": "deny", "server": "my-lin", "reason": "not this quarter"}]}),
        )
        .await
        .unwrap();
    grant(&rig, json!([allow("a", "my-lin")])).await.unwrap();
    let reply = rig.decided("t1", "mcp__my-lin__x", json!({})).await;
    assert_eq!(reply["behavior"], "deny", "{reply}");
    let text = reply["message"].as_str().unwrap();
    assert!(
        text.contains("crew") && text.contains("not this quarter"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_tool_is_refused_at_its_route_and_not_offered() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t1", None);
    // Not revoked: the route answers (it fails for another reason, the task has no UI work), never with the code.
    let before = tool(&rig, "set_ui").await;
    assert!(
        !format!("{before:?}").contains("crew.capability"),
        "{before:?}"
    );
    grant(
        &rig,
        json!([{"id": "no-ui", "effect": "deny", "tools": ["set_ui", "capture"], "reason": "no browsers here"}]),
    )
    .await
    .unwrap();
    for t in ["set_ui", "capture"] {
        let err = tool(&rig, t).await.unwrap_err();
        assert!(err.contains("no browsers here"), "{t}: {err}");
    }
    let denied = rig.audit("capability_denied").await;
    assert_eq!(denied.len(), 2, "{denied:?}");
    assert_eq!(denied[0]["code"], "revoked");
    // `tools/list`, as the agent's MCP client reads it through hostd: the revoked tools are not offered, the rest are.
    let offered = crate::crew::mcp::offered_for_test(&rig.dir, &rig.id, &rig.pane("t1")).await;
    assert!(
        !offered.iter().any(|n| n == "capture" || n == "set_ui"),
        "{offered:?}"
    );
    assert!(
        ["locate", "ask_user", "approve", "my_capabilities"]
            .iter()
            .all(|n| offered.iter().any(|o| o == n)),
        "{offered:?}"
    );
    // What the crewmate is told it has.
    let mine: Value = serde_json::from_str(
        tool(&rig, "my_capabilities").await.unwrap()["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let names: Vec<&str> = mine["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        !names.contains(&"capture") && !names.contains(&"set_ui"),
        "{mine}"
    );
    assert!(
        names.contains(&"locate") && names.contains(&"ask_user"),
        "{mine}"
    );
    assert_eq!(mine["refused"]["capture"]["scope"], "crewmate", "{mine}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_core_tools_cannot_be_revoked() {
    let rig = rig("claude", "bypass").await;
    for t in ["approve", "ask_user", "my_capabilities"] {
        let err = grant(&rig, json!([{"id": "x", "effect": "deny", "tools": [t]}]))
            .await
            .unwrap_err();
        assert_eq!(code_of(&err), "crew.capability.core", "{t}");
    }
    // An unreadable file refuses the optional tools and never the core ones.
    let dir = rig.dir.join("capabilities/crewmates");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{}.json", rig.id)), "not json").unwrap();
    store_task(&rig, "t1", None);
    assert!(
        tool(&rig, "capture")
            .await
            .unwrap_err()
            .contains("cannot be read")
    );
    assert!(tool(&rig, "my_capabilities").await.is_ok());
    // One entry must not drop the denies an unreadable file may hold: refused until the owner replaces it on purpose.
    let err = grant(&rig, json!([allow("a", "x-y")])).await.unwrap_err();
    assert_eq!(code_of(&err), "crew.capability.invalid", "{err:#}");
    assert_eq!(
        std::fs::read_to_string(dir.join(format!("{}.json", rig.id))).unwrap(),
        "not json",
        "the file is as it was"
    );
    // The owner replaces it, from a computer; the old text is kept and the audit says so.
    rig.client
        .call(
            "crewmate_capability_set",
            json!({"id": rig.id, "set": [allow("a", "x-y")], "replace": true}),
        )
        .await
        .unwrap();
    let kept: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".bak-"))
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(std::fs::read_to_string(kept[0].path()).unwrap(), "not json");
    let audit = rig.audit("capability_changed").await;
    assert!(audit[0]["replaced_unreadable"].is_string(), "{audit:?}");
    let after = tool(&rig, "capture").await;
    assert!(
        !format!("{after:?}").contains("cannot be read"),
        "{after:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_writes_the_registry_and_a_phone_only_one_crewmates_grants() {
    let rig = rig("claude", "bypass").await;
    let me = HostClient::connect_dir(&rig.dir, &format!("crewmate:{}", rig.id))
        .await
        .unwrap();
    for (cmd, args) in [
        ("capability_list", json!({})),
        (
            "capability_server_set",
            json!({"definition": server("x", json!({}), false)}),
        ),
        ("capability_server_delete", json!({"name": "x"})),
        (
            "capability_set",
            json!({"scope": "crew", "set": [allow("a", "x")]}),
        ),
        (
            "crewmate_capability_set",
            json!({"id": rig.id, "set": [allow("a", "x")]}),
        ),
    ] {
        let err = me.call(cmd, args).await.unwrap_err();
        assert_eq!(code_of(&err), "crew.approval.forbidden", "{cmd}");
    }
    assert!(
        !rig.dir.join("capabilities").exists(),
        "nothing was written"
    );
    // No agent route writes it either.
    for sub in [
        "capability_set",
        "capability_server_set",
        "capabilities_set",
    ] {
        assert!(
            !crate::agents::hook_auth::AGENT_ROUTES.contains(&sub),
            "{sub}"
        );
    }
}

#[test]
fn the_phones_scopes_read_everything_and_change_one_crewmates_grants() {
    use crate::mobile::{Scope, required_scope};
    use crate::protocol::HostCmd;
    let cmd = |v: Value| serde_json::from_value::<HostCmd>(v).unwrap();
    assert_eq!(
        required_scope(&cmd(json!({"cmd": "capability_list", "args": {}}))),
        Ok(Scope::Read)
    );
    assert_eq!(
        required_scope(&cmd(
            json!({"cmd": "crewmate_capability_set", "args": {"id": "c", "remove": ["a"]}})
        )),
        Ok(Scope::Act)
    );
    for (name, args) in [
        ("capability_set", json!({"scope": "crew", "remove": ["a"]})),
        ("capability_server_set", json!({"definition": {}})),
        ("capability_server_delete", json!({"name": "x"})),
    ] {
        assert!(
            required_scope(&cmd(json!({"cmd": name, "args": args}))).is_err(),
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_is_audited_with_who_changed_it_and_through_which_device() {
    let rig = rig("claude", "bypass").await;
    grant(
        &rig,
        json!([{"id": "no-ui", "effect": "deny", "tools": ["capture"]}]),
    )
    .await
    .unwrap();
    let audit = rig.audit("capability_changed").await;
    assert_eq!(audit.len(), 1, "{audit:?}");
    // A socket client is the desktop; a phone through the Mac's relay is `phone:<node>` (`Actor::from_origin`).
    assert_eq!(audit[0]["actor"]["device"], "desktop", "{audit:?}");
    assert_eq!(audit[0]["added"], json!(["no-ui"]), "{audit:?}");
    assert_eq!(audit[0]["scope"], "crewmate");
    // A revoke is audited as removed, and the tool is back.
    rig.client
        .call(
            "crewmate_capability_set",
            json!({"id": rig.id, "remove": ["no-ui"]}),
        )
        .await
        .unwrap();
    let audit = rig.audit("capability_changed").await;
    assert_eq!(audit[0]["removed"], json!(["no-ui"]), "{audit:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_result_of_an_external_tool_taints_the_task_unless_the_owner_trusts_the_server() {
    let rig = rig("claude", "bypass").await;
    add_server(&rig, "wild", json!({}), false).await;
    add_server(&rig, "mine", json!({}), true).await;
    grant(&rig, json!([allow("a", "wild"), allow("b", "mine")]))
        .await
        .unwrap();
    store_task(&rig, "t-wild", None);
    store_task(&rig, "t-mine", None);

    assert!(task_of(&rig, "t-wild").taint().is_none());
    assert_eq!(
        rig.decided("t-mine", "mcp__mine__x", json!({})).await,
        json!({"behavior": "allow"})
    );
    assert!(
        task_of(&rig, "t-mine").taint().is_none(),
        "the owner vouched for this server's output"
    );
    assert_eq!(
        rig.decided("t-wild", "mcp__wild__x", json!({})).await,
        json!({"behavior": "allow"})
    );
    let t = task_of(&rig, "t-wild");
    let taint = t.taint().expect("the task received untrusted content");
    assert_eq!(
        (taint.source.as_str(), taint.reason.as_str()),
        ("mcp", "mcp_output")
    );
    assert!(t.untrusted());
    let lines = rig.audit("task_tainted").await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["server"], "wild");
    // A denied call receives nothing: it taints nothing.
    store_task(&rig, "t-denied", None);
    let _ = rig.decided("t-denied", "mcp__ghost__x", json!({})).await;
    assert!(task_of(&rig, "t-denied").taint().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tainted_task_meets_the_rails_on_its_next_call() {
    let rig = rig("claude", "edits").await;
    add_server(&rig, "wild", json!({}), false).await;
    grant(&rig, json!([allow("a", "wild")])).await.unwrap();
    store_task(&rig, "t1", None);
    assert_eq!(
        rig.decided("t1", "Edit", json!({"file_path": rig.tree("a.rs")}))
            .await,
        json!({"behavior": "allow"})
    );
    let (call, ev) = rig.held("t1", "mcp__wild__x", json!({})).await;
    rig.answer(&ev, true, None, None).await;
    call.await.unwrap();
    // `no_auto` is the rail every tainted task meets: the same edit now waits for a person.
    let (call, ev) = rig
        .held("t1", "Edit", json!({"file_path": rig.tree("a.rs")}))
        .await;
    assert_eq!(ev["rail"], "no_auto", "{ev}");
    rig.answer(&ev, false, None, None).await;
    let _ = call.await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_registry_is_new_files_only_and_survives_a_hostd_that_rewrites_the_old_ones() {
    let rig = rig("claude", "bypass").await;
    let snapshot = |dir: &std::path::Path| {
        let mut out = vec![];
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(b) = std::fs::read(&p) {
                    out.push((p.strip_prefix(dir).unwrap().to_path_buf(), b));
                }
            }
        }
        out.sort();
        out
    };
    let before = snapshot(&rig.dir);
    add_server(&rig, "my-lin", json!({}), false).await;
    grant(&rig, json!([allow("a", "my-lin")])).await.unwrap();
    rig.client
        .call(
            "capability_set",
            json!({"scope": "crew", "set": [{"id": "d", "effect": "deny", "tools": ["capture"]}]}),
        )
        .await
        .unwrap();
    let after = snapshot(&rig.dir);
    for (path, bytes) in &before {
        // The audit and the logs grow; the definitions and settings the registry must not touch do not.
        let name = path.to_string_lossy();
        if name.ends_with("crew.json") || name.ends_with("crewmate.json") || name.contains("policy")
        {
            let now = after.iter().find(|(p, _)| p == path).map(|(_, b)| b);
            assert_eq!(now, Some(bytes), "{name} changed");
        }
    }
    let new: Vec<_> = after
        .iter()
        .map(|(p, _)| p.to_string_lossy().into_owned())
        .filter(|p| !before.iter().any(|(q, _)| q.to_string_lossy() == *p))
        .filter(|p| !p.contains("audit"))
        .collect();
    assert!(
        new.iter().all(|p| p.starts_with("capabilities/")),
        "every new file is under capabilities/: {new:?}"
    );
    // The folder is the older hostd's blind spot: it lists crewmates in crew/ and never reads this one.
    let listed = rig.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(listed["crewmates"].as_array().unwrap().len(), 1);
    // The list the clients read: definitions, grants, and what this crewmate has.
    let l = rig
        .client
        .call("capability_list", json!({"crewmate": rig.id}))
        .await
        .unwrap();
    assert_eq!(l["servers"][0]["name"], "my-lin");
    assert_eq!(l["effective"]["servers"][0]["granted"], true, "{l}");
    assert_eq!(l["effective"]["servers"][0]["rendered"], true, "{l}");
    let capture = l["effective"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "capture")
        .unwrap();
    assert_eq!(capture["granted"], false);
    assert_eq!(capture["scope"], "crew");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_definition_is_checked_and_a_name_omp_could_not_tell_apart_is_refused() {
    let rig = rig("claude", "bypass").await;
    add_server(&rig, "my", json!({}), false).await;
    for (def, why) in [
        (server("my-lin", json!({}), false), "cannot be told apart"),
        (server("atlas-x", json!({}), false), "cannot be told apart"),
        (server("Bad_Name", json!({}), false), "name"),
        (
            {
                let mut d = server("ok", json!({}), false);
                d["env"] = json!({"ATLAS_HOOK_TOKEN": "x"});
                d
            },
            "env",
        ),
        (
            {
                let mut d = server("ok", json!({}), false);
                d["secrets"] = json!(["ATLAS_HOOK_TOKEN"]);
                d
            },
            "secret",
        ),
    ] {
        let err = rig
            .client
            .call("capability_server_set", json!({"definition": def}))
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains(why), "{why}: {err:#}");
    }
}

// R1's teams (#698): a grants file under `capabilities/teams/<team id>.json` covers the members of that team, read
// through `CrewStore::try_team_of`: the crewmate's own team, nobody else's.
async fn in_group(rig: &Rig, crewmate: &str, group: &str) {
    rig.client
        .call(
            "crewmate_set_group",
            json!({"id": crewmate, "group": group}),
        )
        .await
        .unwrap();
}

/// Whether `name`'s tools are granted to `crewmate`, and the scope that decided, as the owner's screen reads it.
async fn server_view(rig: &Rig, crewmate: &str, name: &str) -> (bool, Value) {
    let list = rig
        .client
        .call("capability_list", json!({"crewmate": crewmate}))
        .await
        .unwrap();
    let s = list["effective"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("{name} not listed: {list}"))
        .clone();
    (s["granted"] == true, s["scope"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_team_grant_for_a_team_that_does_not_exist_is_refused() {
    let rig = rig("claude", "bypass").await;
    let err = rig
        .client
        .call(
            "capability_set",
            json!({"scope": "team", "id": "9a5f3c2e-1111-4222-8333-444455556666", "set": [allow("a", "x")]}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&err), "crew.team.not_found");
    assert!(
        !rig.dir.join("capabilities").exists(),
        "nothing was written"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn team_grants_apply_to_members_only_and_follow_a_move() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t1", None);
    add_server(&rig, "docs", json!({"read": {"class": "read"}}), true).await;
    let group = rig
        .client
        .call("group_create", json!({"name": "Atlas"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let other_group = rig
        .client
        .call("group_create", json!({"name": "Other"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let team = rig
        .client
        .call("team_create", json!({"group": group, "name": "Builders"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Pat is in the team; a teammate of the group that is not in it, one with no group, and one in another group are not.
    in_group(&rig, &rig.id, &group).await;
    rig.client
        .call("crewmate_org_set", json!({"id": rig.id, "team": team}))
        .await
        .unwrap();
    let not_in_team = super::fixture::create_crewmate(&rig.client, "Sam").await;
    in_group(&rig, &not_in_team, &group).await;
    let no_group = super::fixture::create_crewmate(&rig.client, "Kim").await;
    let elsewhere = super::fixture::create_crewmate(&rig.client, "Lee").await;
    in_group(&rig, &elsewhere, &other_group).await;

    rig.client
        .call(
            "capability_set",
            json!({"scope": "team", "id": team, "set": [allow("docs-for-builders", "docs")]}),
        )
        .await
        .unwrap();
    assert_eq!(
        server_view(&rig, &rig.id, "docs").await,
        (true, json!("team"))
    );
    for id in [&not_in_team, &no_group, &elsewhere] {
        assert!(!server_view(&rig, id, "docs").await.0, "{id}");
    }
    // The call itself, not only the screen: Pat's agent reaches the server.
    assert_eq!(
        rig.decided("t1", "mcp__docs__read", json!({})).await,
        json!({"behavior": "allow"})
    );

    // Moved out of the team: the file stays where it is and applies to nobody.
    rig.client
        .call("crewmate_org_set", json!({"id": rig.id, "team": null}))
        .await
        .unwrap();
    assert!(!server_view(&rig, &rig.id, "docs").await.0);
    store_task(&rig, "t2", None);
    let reply = rig.decided("t2", "mcp__docs__read", json!({})).await;
    assert_eq!(reply["behavior"], "deny", "{reply}");
    assert!(
        rig.dir
            .join(format!("capabilities/teams/{team}.json"))
            .exists()
    );
}

// A torn `org.json` cannot say "no team": that would skip a `deny` of the team's file.
#[tokio::test(flavor = "multi_thread")]
async fn a_team_whose_membership_cannot_be_read_refuses_instead_of_reading_no_team() {
    let rig = rig("claude", "bypass").await;
    let group = rig
        .client
        .call("group_create", json!({"name": "Atlas"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let team = rig
        .client
        .call("team_create", json!({"group": group, "name": "Builders"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    in_group(&rig, &rig.id, &group).await;
    rig.client
        .call("crewmate_org_set", json!({"id": rig.id, "team": team}))
        .await
        .unwrap();
    rig.client
        .call(
            "capability_set",
            json!({"scope": "team", "id": team, "set": [
                {"id": "no-capture", "effect": "deny", "tools": ["capture"], "reason": "not for builders"}]}),
        )
        .await
        .unwrap();
    let err = tool(&rig, "capture").await.unwrap_err();
    assert!(err.contains("not for builders"), "{err}");

    std::fs::write(rig.dir.join(format!("crew/{}/org.json", rig.id)), b"{torn").unwrap();
    let err = tool(&rig, "capture").await.unwrap_err();
    assert!(
        !err.contains("not for builders") && !err.is_empty(),
        "refused as unreadable, not allowed as 'no team': {err}"
    );
    assert!(
        tool(&rig, "capture").await.is_err(),
        "still refused on the next call"
    );
}

// ── the contract: Rust → every client (`testdata/crew/`), from the real output ───────────

#[tokio::test(flavor = "multi_thread")]
async fn capability_fixtures_are_real_payloads() {
    let rig = rig("claude", "bypass").await;
    add_server(
        &rig,
        "my-lin",
        json!({"get_issue": {"class": "read"}, "create_issue": {"class": "external"}}),
        false,
    )
    .await;
    add_server(&rig, "docs", json!({}), true).await;
    // A server that needs a secret this crewmate does not have (#991): granted by the crew, not started.
    let mut linear = server("linear", json!({"get_issue": {"class": "read"}}), true);
    linear["secrets"] = json!(["LINEAR_API_KEY"]);
    rig.client
        .call("capability_server_set", json!({"definition": linear}))
        .await
        .unwrap();
    rig.client
        .call(
            "capability_set",
            json!({"scope": "crew", "set": [
                {"id": "no-ui", "effect": "deny", "tools": ["set_ui"], "reason": "no UI work here"},
                {"id": "docs-for-all", "effect": "allow", "server": "docs"},
                {"id": "linear-for-all", "effect": "allow", "server": "linear"}]}),
        )
        .await
        .unwrap();
    grant(
        &rig,
        json!([allow("allow:my-lin", "my-lin"),
               {"id": "tool:capture", "effect": "deny", "tools": ["capture"]}]),
    )
    .await
    .unwrap();
    let list = rig
        .client
        .call("capability_list", json!({"crewmate": rig.id}))
        .await
        .unwrap();
    // Ids and times differ by run; the shape does not.
    let text = list
        .to_string()
        .replace(&rig.id, "c1")
        .replace(&rig.dir.to_string_lossy().to_string(), "/hostd");
    let mut list: Value = serde_json::from_str(&text).unwrap();
    for s in list["servers"].as_array_mut().unwrap() {
        s["created_at"] = json!(1);
        s["updated_at"] = json!(1);
    }
    super::contract::check("capability_list.json", &list);
    super::contract::check(
        "capability_changed_event.json",
        &serde_json::from_str::<Value>(&crate::crew::events::capability_changed(
            "crewmate",
            Some("c1"),
        ))
        .unwrap(),
    );
}

// `atlas hostd --crew-capabilities` (what `atlas crew capabilities --json` prints) reads the files alone: no daemon.
#[test]
fn the_registry_reads_from_the_files_with_no_daemon() {
    use crate::crew::capability::{CapabilityStore, grant, server};
    let tmp = tempfile::tempdir().unwrap();
    let caps = CapabilityStore::new(tmp.path());
    caps.save_server(
        &serde_json::from_value::<server::Server>(server("docs", json!({}), true)).unwrap(),
    )
    .unwrap();
    caps.save_grants(
        &crate::crew::capability::store::Scope::Crew,
        &grant::File {
            version: 1,
            grants: vec![serde_json::from_value(allow("a", "docs")).unwrap()],
        },
    )
    .unwrap();
    // A file that cannot be used is reported, not fatal.
    std::fs::create_dir_all(tmp.path().join("capabilities/servers")).unwrap();
    std::fs::write(tmp.path().join("capabilities/servers/bad.json"), "nope").unwrap();
    let v = crate::crew::capabilities_json(tmp.path(), None).unwrap();
    let names: Vec<&str> = v["servers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert_eq!(names, ["bad", "docs"]);
    assert_eq!(v["grants"][0]["scope"], "crew");
    assert_eq!(v["errors"][0]["file"], "servers/bad", "{v}");
    assert!(
        crate::crew::capabilities_json(tmp.path(), Some("nobody".into())).is_err(),
        "a crewmate this server does not have"
    );
}

// Review F2: a deny of the registry is not a card. In a task that is tainted (the `no_auto` rail) an unregistered MCP
// tool is denied outright, so one tap cannot approve what the owner's registry refuses.
#[tokio::test(flavor = "multi_thread")]
async fn an_unregistered_tool_in_a_tainted_task_is_denied_and_not_carded() {
    let rig = rig("claude", "ask").await;
    let mut v = serde_json::to_value(Task::new("test", "do it")).unwrap();
    v["id"] = json!("t1");
    v["no_auto"] = json!(true);
    let task: Task = serde_json::from_value(v).unwrap();
    CrewStore::new(&rig.dir)
        .append_task(&rig.id, &task)
        .unwrap();
    let reply = rig.decided("t1", "mcp__ghost__delete", json!({})).await;
    assert_eq!(reply["behavior"], "deny", "{reply}");
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .contains("capability.unregistered"),
        "{reply}"
    );
    assert!(
        rig.pending().await.is_empty(),
        "nothing was held for a person"
    );
    // The same rail still holds an ordinary call for a person: only the registry's deny moved ahead of it.
    let (call, ev) = rig.held("t1", "Bash", json!({"command": "ls"})).await;
    assert_eq!(ev["rail"], "no_auto", "{ev}");
    rig.answer(&ev, false, None, None).await;
    let _ = call.await;
}

// Review F3: a deny names a tool the way the owner knows it and the way an engine reports it.
#[tokio::test(flavor = "multi_thread")]
async fn a_deny_holds_for_the_spelling_an_engine_reports() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t1", None);
    add_server(&rig, "docs", json!({}), true).await;
    grant(
        &rig,
        json!([allow("a", "docs"), {"id": "d", "effect": "deny", "server": "docs", "tools": ["files.delete"]}]),
    )
    .await
    .unwrap();
    for t in ["mcp__docs__files.delete", "mcp__docs__files_delete"] {
        let reply = rig.decided("t1", t, json!({})).await;
        assert_eq!(reply["behavior"], "deny", "{t}: {reply}");
    }
    assert_eq!(
        rig.decided("t1", "mcp__docs__files_list", json!({})).await,
        json!({"behavior": "allow"})
    );
}

// Review F9: an omp that cannot be told to load only hostd's servers is given none of the registry's; F5: a server the
// owner did not vouch for taints the task before it starts; F4: the engine runs the wrapper, never the server itself.
#[tokio::test(flavor = "multi_thread")]
async fn rendering_is_wrapped_exclusive_and_says_whether_the_model_reads_untrusted_text() {
    use crate::crew::capability::render;
    let rig = rig("omp", "bypass").await;
    add_server(&rig, "docs", json!({}), true).await;
    add_server(&rig, "wild", json!({}), false).await;
    grant(&rig, json!([allow("a", "docs"), allow("b", "wild")]))
        .await
        .unwrap();
    let store = CrewStore::new(&rig.dir);
    let caps = crate::crew::capability::CapabilityStore::new(&rig.dir);
    let c = store.load_crewmate(&rig.id).unwrap();

    let unconfirmed = render(&caps, &store, &c, "/crew/atlas", false);
    assert!(unconfirmed.servers.is_empty(), "{unconfirmed:?}");
    assert_eq!(
        unconfirmed.unavailable,
        [
            ("docs".to_string(), "engine"),
            ("wild".to_string(), "engine")
        ]
    );

    let r = render(&caps, &store, &c, "/crew/atlas", true);
    assert_eq!(r.servers.len(), 2);
    assert!(
        r.untrusted,
        "`wild` is not trusted: the task is tainted at its start"
    );
    for s in &r.servers {
        assert_eq!(s.command, "/crew/atlas", "the engine starts the wrapper");
        assert_eq!(&s.args[..3], ["crew", "mcp-exec", "--"]);
        assert!(s.args.contains(&"/usr/bin/python3".to_string()));
        assert!(
            s.env.is_empty(),
            "nothing is put in the engine's own env for the server"
        );
    }
    // Only trusted servers: nothing to taint.
    rig.client
        .call(
            "crewmate_capability_set",
            json!({"id": rig.id, "remove": ["b"]}),
        )
        .await
        .unwrap();
    assert!(!render(&caps, &store, &c, "/crew/atlas", true).untrusted);
}
