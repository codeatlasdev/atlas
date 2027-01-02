//! Teams of agents: a lead with workers, a review loop and overnight work, over the fake engines. What an agent says to
//! another goes through the real mail; a tick of its delivery is run by hand.

use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use super::delegate;
use super::tests::{Rig, of};
use super::tests_one_agent::{OMP_APPROVAL, answers, answers_each, hangs};
use crate::protocol::HostCmd;

/// An opencode that records how it was run and answers one turn.
fn opencode(rig: &Rig) {
    let at = rig.path("work").parent().unwrap().display().to_string();
    let run = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> {at}/oc.argv\nprintf '%s' \"$OPENCODE_CONFIG_CONTENT\" > {at}/oc.config\n\
         cat > {at}/oc.stdin\necho '{{\"type\":\"text\",\"sessionID\":\"ses_1\",\"part\":{{\"id\":\"p\",\"text\":\"ok\"}}}}'\n"
    );
    let file = rig.path("opencode");
    std::fs::write(&file, run).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn read(rig: &Rig, name: &str) -> String {
    std::fs::read_to_string(rig.path(name)).unwrap_or_default()
}

async fn opencode_turn(rig: &Rig, mode: &str, words: &str) -> Value {
    opencode(rig);
    let chat = rig.open("opencode").await;
    rig.ok("chat_options", json!({"conversation": chat, "mode": mode}))
        .await;
    rig.send(&chat, "m1", words).await;
    rig.settled(&chat, "done").await;
    serde_json::from_str(&read(rig, "oc.config")).unwrap_or_default()
}

// opencode's own rules allow everything: under "ask first" it ran tools with no card.
#[tokio::test(flavor = "multi_thread")]
async fn opencode_below_bypass_is_run_with_rules_that_deny_what_would_ask() {
    for (mode, edits) in [("manual", false), ("acceptEdits", true)] {
        let rig = Rig::new();
        let config = opencode_turn(&rig, mode, "go").await;
        let argv = read(&rig, "oc.argv");
        assert!(argv.contains("--agent\natlas-limited\n"), "{argv}");
        assert!(!argv.contains("--auto"), "{argv}");
        let rules = config["agents"]["atlas-limited"]["permissions"]
            .as_array()
            .unwrap_or_else(|| panic!("{mode}: {config}"));
        assert_eq!(
            rules[0],
            json!({"action": "*", "resource": "*", "effect": "deny"})
        );
        let allowed = |action: &str| {
            rules
                .iter()
                .any(|r| r["action"] == action && r["effect"] == "allow")
        };
        assert!(allowed("read") && !allowed("shell"), "{mode}: {config}");
        assert_eq!(allowed("edit"), edits, "{mode}: {config}");
    }
    let rig = Rig::new();
    let config = opencode_turn(&rig, "bypassPermissions", "go").await;
    let argv = read(&rig, "oc.argv");
    assert!(argv.contains("--auto"), "{argv}");
    assert!(config["agents"].is_null(), "{config}");
}

// A message of several words reached opencode's model wrapped in quotes with escapes.
#[tokio::test(flavor = "multi_thread")]
async fn opencode_gets_the_words_unaltered_on_its_input_and_has_the_atlas_tools() {
    let rig = Rig::new();
    let words = "-n \"x\" it's\n\n  two words";
    let config = opencode_turn(&rig, "manual", words).await;
    assert_eq!(read(&rig, "oc.stdin"), words);
    assert!(!read(&rig, "oc.argv").contains("two words"));
    let server = &config["mcp"]["servers"]["atlas"];
    assert_eq!(server["command"][1], "mcp", "{config}");
}

/// One tick of the mail's delivery, and time for what it starts.
async fn tick(rig: &Rig) {
    crate::mail::run_once(&rig.hub).await;
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
}

/// The reports of helpers that `chat` was given, after ticking until there are `n` (or long enough for one more).
async fn reports(rig: &Rig, chat: &str, n: usize) -> Vec<String> {
    let mut found = Vec::new();
    let mut after = 0;
    for _ in 0..300 {
        tick(rig).await;
        found = rig
            .thread(chat)
            .await
            .iter()
            .filter_map(|l| l["prompt"]["text"].as_str())
            .filter(|t| t.contains("Your helper"))
            .map(String::from)
            .collect();
        if found.len() >= n {
            after += 1;
            if after > 15 {
                break;
            }
        }
    }
    found
}

/// A helper as the person starts one: `chat_delegate` also proves its caller by the connection.
async fn delegate(
    rig: &Rig,
    parent: &str,
    agent: &str,
    id: &str,
    model: Option<&str>,
) -> (String, String) {
    let request = delegate::Request {
        agent: agent.into(),
        task: "go".into(),
        client_id: id.into(),
        conversation: Some(parent.into()),
        model: model.map(Into::into),
        ..delegate::Request::default()
    };
    let v = delegate::start(&rig.hub, delegate::Asker::Person, request)
        .await
        .unwrap();
    (
        v["conversation"].as_str().unwrap().into(),
        v["name"].as_str().unwrap().into(),
    )
}

async fn helper(rig: &Rig, parent: &str, agent: &str, id: &str) -> (String, String) {
    delegate(rig, parent, agent, id, None).await
}

fn says(rig: &Rig, turns: usize) {
    rig.script("claude", &answers_each(turns));
    rig.script("codex", &answers_each(turns));
}

// A lead that says "waiting for my worker" had that reported as its result.
#[tokio::test(flavor = "multi_thread")]
async fn a_lead_reports_once_its_own_helpers_ended_and_it_finished_after_them() {
    let rig = Rig::new();
    says(&rig, 6);
    // The lead's first turn ends only once it has its worker.
    let all = answers_each(6);
    let end = all.find(r#"{"type":"result""#).unwrap();
    rig.script(
        "claude",
        &format!("{}!wait go\n{}", &all[..end], &all[end..]),
    );
    rig.script("omp", OMP_APPROVAL);
    let boss = rig.open("claude").await;
    let (lead, _) = helper(&rig, &boss, "claude", "lead").await;
    let (worker, _) = helper(&rig, &lead, "omp", "w1").await;
    let ask = rig.ask(&worker).await;
    std::fs::write(rig.path("go"), "").unwrap();
    rig.settled(&lead, "done").await;
    assert_eq!(reports(&rig, &boss, 1).await, Vec::<String>::new());
    rig.answer(&worker, &ask, json!({"allow": true})).await;
    let got = reports(&rig, &boss, 1).await;
    assert_eq!(got.len(), 1, "{got:#?}");
    let lead_turns = of(&rig.thread(&lead).await, "phase")
        .iter()
        .filter(|l| l["event"]["phase"] == "done")
        .count();
    // Its first, the one about its worker waiting, and the one about the result.
    assert_eq!(lead_turns, 3);
}

// Work sent to a helper after its first report never came back.
#[tokio::test(flavor = "multi_thread")]
async fn every_job_the_parent_gives_a_helper_is_reported_once() {
    let rig = Rig::new();
    says(&rig, 8);
    let boss = rig.open("claude").await;
    let (_, name) = helper(&rig, &boss, "claude", "h").await;
    assert_eq!(reports(&rig, &boss, 1).await.len(), 1);
    let parent = crate::mail::chat_key(&boss);
    crate::mail::put_as(&rig.hub, &parent, json!({"to": name, "text": "again"})).unwrap();
    assert_eq!(reports(&rig, &boss, 2).await.len(), 2);
    crate::mail::put_as(
        &rig.hub,
        &parent,
        json!({"to": name, "text": "and once more"}),
    )
    .unwrap();
    assert_eq!(reports(&rig, &boss, 3).await.len(), 3);
}

// Ten rounds of review between a lead and its reviewer, with the same verdict, then thirty between strangers: nothing
// is refused for how long two agents talk.
#[tokio::test(flavor = "multi_thread")]
async fn two_agents_talk_for_as_many_rounds_as_their_work_takes() {
    let rig = Rig::new();
    rig.script("claude", &hangs());
    rig.script("codex", &hangs());
    let boss = rig.open("claude").await;
    let (rev, name) = helper(&rig, &boss, "codex", "rev").await;
    let (lead, reviewer) = (crate::mail::chat_key(&boss), crate::mail::chat_key(&rev));
    for round in 1..=10 {
        let text = format!("review round {round}");
        let sent = crate::mail::put_as(
            &rig.hub,
            &lead,
            json!({"to": name, "text": text, "ask": true}),
        )
        .unwrap_or_else(|e| panic!("round {round}: {e:?}"));
        crate::mail::put_as(
            &rig.hub,
            &reviewer,
            json!({"reply_to": sent["id"], "text": "LGTM"}),
        )
        .unwrap_or_else(|e| panic!("verdict {round}: {e:?}"));
    }

    let other = rig.open("claude").await;
    let stranger = crate::mail::chat_key(&other);
    let named = crate::mail::names(
        &rig.hub,
        &[
            (stranger.clone(), rig.path("work"), "claude".into()),
            (lead.clone(), rig.path("work"), "claude".into()),
        ],
    );
    rig.send(&other, "s1", "go").await;
    let mut last = json!({"to": named[0], "text": "ping 0", "ask": true});
    for round in 1..=30 {
        let from = if round % 2 == 1 { &lead } else { &stranger };
        let sent = crate::mail::put_as(&rig.hub, from, last.clone())
            .unwrap_or_else(|e| panic!("stranger round {round}: {e:?}"));
        last = json!({"reply_to": sent["id"], "text": format!("pong {round}")});
    }
}

// A helper that waits for a permission looked 'working', and its parent was not told.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_waits_for_a_person_is_listed_as_waiting_and_its_parent_is_told_once() {
    let rig = Rig::new();
    says(&rig, 3);
    rig.script("omp", OMP_APPROVAL);
    let boss = rig.open("claude").await;
    rig.send(&boss, "m1", "go").await;
    rig.settled(&boss, "done").await;
    let (worker, name) = helper(&rig, &boss, "omp", "w").await;
    rig.ask(&worker).await;
    let told = reports(&rig, &boss, 1).await;
    assert_eq!(told.len(), 1, "{told:#?}");
    assert!(
        told[0].contains("waiting") && told[0].contains("permission"),
        "{told:#?}"
    );
    let listed = crate::mail::handle(&rig.hub, HostCmd::Agents {}, 0)
        .await
        .unwrap();
    let row = listed["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == name.as_str())
        .unwrap();
    assert_eq!(row["state"], "waiting", "{row}");
    assert_eq!(row["needs"], "approval", "{row}");
}

// A helper's model became the person's default.
#[tokio::test(flavor = "multi_thread")]
async fn what_an_agent_chose_for_its_helper_is_not_the_persons_default() {
    let rig = Rig::new();
    rig.script("claude", &answers());
    let mine = rig.open("claude").await;
    let (h, _) = delegate(&rig, &mine, "claude", "h", Some("the-helpers")).await;
    rig.settled(&h, "done").await;
    let next = rig.open("claude").await;
    let view = rig.ok("chat_open", json!({"conversation": next})).await;
    assert_eq!(view["options"]["model"], Value::Null, "{view}");
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let mut cmd = std::process::Command::new("git");
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir);
    assert!(cmd.status().unwrap().success(), "git {args:?}");
}

// `--worktree` in a folder Atlas did not know failed, and the next step did not help.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_gets_a_worktree_of_a_repository_atlas_did_not_know_and_hears_what_stayed_behind()
{
    let rig = Rig::new();
    says(&rig, 1);
    let work = rig.path("work");
    git(&work, &["init", "-q"]);
    git(&work, &["commit", "-q", "--allow-empty", "-m", "first"]);
    std::fs::write(work.join("draft.txt"), "x").unwrap();
    let boss = rig.open("claude").await;
    rig.ok("chat_trust", json!({"dir": work})).await;
    let request = delegate::Request {
        agent: "claude".into(),
        task: "go".into(),
        client_id: "w".into(),
        conversation: Some(boss),
        worktree: true,
        ..delegate::Request::default()
    };
    let made = delegate::start(&rig.hub, delegate::Asker::Person, request)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(made["uncommitted"], json!(["draft.txt"]), "{made}");
    let view = rig
        .ok(
            "chat_open",
            json!({"conversation": made["conversation"], "peek": true}),
        )
        .await;
    let cwd = std::path::Path::new(view["cwd"].as_str().unwrap());
    assert!(cwd != work && cwd.join(".git").is_file(), "{view}");
}

// A role says the engine, the model and the instructions, and never more power than the parent has.
#[tokio::test(flavor = "multi_thread")]
async fn a_role_of_the_repository_shapes_the_helper_and_gives_it_no_more_than_its_parent() {
    let rig = Rig::new();
    says(&rig, 1);
    let roles = rig.path("work").join(".atlas/agents");
    std::fs::create_dir_all(&roles).unwrap();
    std::fs::write(
        roles.join("reviewer.md"),
        "---\nengine: claude\nmodel: careful\nmode: bypass\ndescription: reads diffs\n---\nOnly review.\n",
    )
    .unwrap();
    let boss = rig.open("claude").await;
    rig.ok("chat_trust", json!({"dir": rig.path("work")})).await;
    let request = delegate::Request {
        task: "go".into(),
        client_id: "r".into(),
        conversation: Some(boss.clone()),
        role: Some("reviewer".into()),
        ..delegate::Request::default()
    };
    let made = delegate::start(&rig.hub, delegate::Asker::Person, request)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    let view = rig
        .ok(
            "chat_open",
            json!({"conversation": made["conversation"], "peek": true}),
        )
        .await;
    assert_eq!(view["agent"], "claude");
    assert_eq!(view["options"]["model"], "careful", "{view}");
    assert_eq!(view["options"]["mode"], "manual", "the parent asks: {view}");
    assert_eq!(view["profile"]["instructions"], "Only review.", "{view}");

    let request = delegate::Request {
        task: "go".into(),
        client_id: "x".into(),
        conversation: Some(boss),
        role: Some("nobody".into()),
        ..delegate::Request::default()
    };
    let refused = delegate::start(&rig.hub, delegate::Asker::Person, request)
        .await
        .unwrap_err();
    assert!(
        format!("{refused:?}").contains(".atlas/agents/nobody.md"),
        "{refused:?}"
    );
}

// The New chat of the desktop shows the mode before the first words, and the person chooses it there.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_chat_takes_the_mode_the_person_chooses_and_the_picker_says_it_next_time() {
    let rig = Rig::new();
    let modes = rig.ok("chat_models", json!({})).await;
    let claude = &modes["engines"]["claude"];
    assert!(
        claude["modes"]
            .as_array()
            .unwrap()
            .contains(&json!("acceptEdits")),
        "{claude}"
    );
    assert!(claude.get("mode").is_none(), "nothing chosen yet: {claude}");
    let v = rig
        .ok(
            "chat_open",
            json!({"agent": "claude", "cwd": rig.path("work"), "mode": "acceptEdits"}),
        )
        .await;
    assert_eq!(v["options"]["mode"], "acceptEdits", "{v}");
    let modes = rig.ok("chat_models", json!({})).await;
    assert_eq!(modes["engines"]["claude"]["mode"], "acceptEdits");
    let refused = rig
        .call(
            "chat_open",
            json!({"agent": "claude", "cwd": rig.path("work"), "mode": "yolo"}),
        )
        .await;
    assert!(refused.is_err_and(|e| e.contains("chat.unsupported")));
}

// codex in a mode that asks refused its own MCP tools (`user rejected MCP tool call`), the only way it reaches Atlas
// from its sandbox: its question about the call was answered with an error. The frame is codex's own.
#[test]
fn codex_asks_the_person_before_an_mcp_tool_and_runs_it_on_a_yes() {
    use super::driver::{Answer, Out, Outs};
    let mut codex = super::adapter::of(std::path::Path::new("/nobody"), "codex")
        .unwrap()
        .driver("/work".into(), None);
    let frame = json!({"method": "mcpServer/elicitation/request", "id": 0, "params": {"threadId": "t",
        "turnId": "u", "serverName": "atlas", "environmentId": null, "mode": "form",
        "_meta": {"codex_approval_kind": "mcp_tool_call", "persist": ["session", "always"],
            "tool_name": "atlas_agents", "tool_params": {}, "tool_params_display": []},
        "message": "Allow the atlas MCP server to run tool \"atlas_agents\"?",
        "requestedSchema": {"type": "object", "properties": {}}}});
    for (allow, action) in [(true, "accept"), (false, "decline")] {
        let mut out = Outs::new();
        codex.line(&frame, &mut out);
        let Some(Out::Ask(ask)) = out.pop_front() else {
            panic!("no card: {out:?}");
        };
        assert!(!ask.question);
        assert_eq!(ask.tool, "atlas_agents");
        let mut said = Outs::new();
        let answer = Answer {
            allow: Some(allow),
            ..Answer::default()
        };
        codex.answer(&ask, &answer, &mut said);
        assert_eq!(
            Vec::from(said),
            [Out::Write(
                json!({"id": 0, "result": {"action": action, "content": {}}})
            )]
        );
    }
}

// The parent's task and the helper's report were drawn as the person's own words, envelope and command included.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_and_a_report_say_who_wrote_them_and_only_those_words() {
    let rig = Rig::new();
    says(&rig, 4);
    let boss = rig.open("claude").await;
    let (worker, name) = helper(&rig, &boss, "claude", "w1").await;
    let task = rig.thread(&worker).await;
    let prompt = &task.iter().find(|l| l["prompt"].is_object()).unwrap()["prompt"];
    assert_eq!(prompt["from"]["kind"], "parent", "{prompt}");
    assert_eq!(prompt["from"]["engine"], "claude", "{prompt}");
    assert_eq!(prompt["text"], "go");
    assert_eq!(reports(&rig, &boss, 1).await.len(), 1);
    let thread = rig.thread(&boss).await;
    let report = thread
        .iter()
        .find(|l| l["prompt"]["from"].is_object())
        .map(|l| &l["prompt"])
        .unwrap();
    assert_eq!(report["from"]["kind"], "agent", "{report}");
    assert_eq!(report["from"]["name"], name.as_str(), "{report}");
    assert_eq!(report["from"]["engine"], "claude", "{report}");
    let text = report["text"].as_str().unwrap();
    assert!(text.starts_with("Your helper "), "{text}");
    assert!(!text.contains("atlas agent reply"), "{text}");
}

// A helper started before a chat said who wrote what: its brief stood as the person's own words.
#[tokio::test(flavor = "multi_thread")]
async fn a_brief_stored_before_from_is_said_to_be_the_parents_by_the_delegate_record() {
    let rig = Rig::new();
    says(&rig, 4);
    let boss = rig.open("claude").await;
    let (worker, _) = helper(&rig, &boss, "claude", "w1").await;
    rig.settled(&worker, "done").await;
    let dir = super::record::dir(&rig.hub.dir, &worker).unwrap();
    let mut stripped = 0;
    for file in std::fs::read_dir(dir).unwrap().flatten() {
        let Ok(text) = std::fs::read_to_string(file.path()) else {
            continue;
        };
        let lines: String = text
            .lines()
            .map(|l| match serde_json::from_str::<Value>(l) {
                Ok(mut v) if v["prompt"]["from"].is_object() => {
                    v["prompt"].as_object_mut().unwrap().remove("from");
                    stripped += 1;
                    format!("{v}\n")
                }
                _ => format!("{l}\n"),
            })
            .collect();
        std::fs::write(file.path(), lines).unwrap();
    }
    assert!(stripped > 0, "the record held no brief to strip");
    let thread = rig.thread(&worker).await;
    let prompt = &thread.iter().find(|l| l["prompt"].is_object()).unwrap()["prompt"];
    assert_eq!(prompt["from"]["kind"], "parent", "{prompt}");
    assert_eq!(prompt["from"]["engine"], "claude", "{prompt}");
    assert_eq!(prompt["text"], "go");
}
