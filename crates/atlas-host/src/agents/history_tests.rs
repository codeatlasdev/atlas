use super::*;

fn session(lines: &[String]) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("s.jsonl");
    std::fs::write(&p, lines.join("\n")).unwrap();
    let p = p.to_string_lossy().into_owned();
    (dir, p)
}

fn msg(kind: &str, role: &str, content: Value) -> String {
    json!({"type": kind, "message": {"role": role, "content": content}}).to_string()
}

fn kinds(v: &Value) -> Vec<String> {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap().to_string())
        .collect()
}

/// Older phones read `messages`: still only user and assistant text, in both formats.
#[test]
fn messages_keep_user_and_assistant_text_only_in_both_session_formats() {
    let (_d, p) = session(&[
        json!({"type": "session", "id": "x"}).to_string(),
        msg("message", "user", json!("oi")),
        msg("message", "toolResult", json!("ls output")),
        msg(
            "message",
            "assistant",
            json!([{"type": "toolCall", "id": "c", "name": "bash", "arguments": {}}]),
        ),
        msg(
            "message",
            "assistant",
            json!([{"type": "text", "text": "oi do Mac"}]),
        ),
        json!({"type": "custom_message", "content": "atlas dev is RUNNING"}).to_string(),
        "not json".to_string(),
        msg("user", "user", json!([{"type": "text", "text": "lista"}])),
        msg(
            "assistant",
            "assistant",
            json!([{"type": "text", "text": "- api"}, {"type": "text", "text": "- web"}]),
        ),
    ]);
    let v = read(&p, 200).unwrap();
    let got: Vec<(&str, &str)> = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["role"].as_str().unwrap(), x["text"].as_str().unwrap()))
        .collect();
    assert_eq!(
        got,
        [
            ("user", "oi"),
            ("assistant", "oi do Mac"),
            ("user", "lista"),
            ("assistant", "- api\n- web")
        ]
    );
}

/// The phone shows what the agent is doing: each tool call with its intent, joined to
/// its result by id (omp `toolResult` messages and Claude `tool_result` blocks), an
/// error flagged, and a call still without a result shown as running.
#[test]
fn tool_calls_carry_intent_and_their_result_in_both_formats() {
    let (_d, p) = session(&[
        msg("message", "assistant", json!([
            {"type": "thinking", "thinking": "plan it"},
            {"type": "text", "text": "Vou olhar."},
            {"type": "toolCall", "id": "a", "name": "bash", "intent": "Listing files", "arguments": {"command": "ls -la"}},
            {"type": "toolCall", "id": "b", "name": "read", "arguments": {"path": "x.rs", "i": "Reading x"}},
        ])),
        json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "b", "isError": true,
               "content": [{"type": "text", "text": "no such file"}]}}).to_string(),
        msg("assistant", "assistant", json!([{"type": "tool_use", "id": "c", "name": "Grep", "input": {"pattern": "fn main"}}])),
        msg("user", "user", json!([{"type": "tool_result", "tool_use_id": "c", "content": "src/main.rs:1"}])),
    ]);
    let v = read(&p, 200).unwrap();
    assert_eq!(kinds(&v), ["thinking", "assistant", "tool", "tool", "tool"]);
    let it = &v["items"];
    assert_eq!(
        (
            it[2]["intent"].as_str(),
            it[2]["detail"].as_str(),
            it[2]["status"].as_str()
        ),
        (Some("Listing files"), Some("ls -la"), Some("running"))
    );
    assert_eq!(
        (
            it[3]["intent"].as_str(),
            it[3]["status"].as_str(),
            it[3]["output"].as_str()
        ),
        (Some("Reading x"), Some("error"), Some("no such file"))
    );
    assert_eq!(
        (
            it[4]["detail"].as_str(),
            it[4]["status"].as_str(),
            it[4]["output"].as_str()
        ),
        (Some("fn main"), Some("ok"), Some("src/main.rs:1"))
    );
    // A Claude tool result is a user message, but never a user turn.
    assert_eq!(v["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn a_task_call_lists_its_subagents() {
    let (_d, p) = session(&[msg(
        "message",
        "assistant",
        json!([{"type": "toolCall", "id": "t", "name": "task",
        "arguments": {"tasks": [{"name": "HostScout", "agent": "scout", "task": "map hostd"}, {"name": "UiFix", "task": "edit"}]}}]),
    )]);
    let v = read(&p, 200).unwrap();
    let agents = v["items"][0]["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 2);
    assert_eq!(
        (
            agents[0]["name"].as_str(),
            agents[0]["agent"].as_str(),
            agents[0]["task"].as_str()
        ),
        (Some("HostScout"), Some("scout"), Some("map hostd"))
    );
}

/// Codex rollouts: context messages are not turns, function calls join their output.
#[test]
fn codex_rollout_becomes_a_timeline() {
    let ri = |p: Value| json!({"type": "response_item", "payload": p}).to_string();
    let (_d, p) = session(&[
        ri(
            json!({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "rules"}]}),
        ),
        ri(
            json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>x"}]}),
        ),
        ri(
            json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "roda os testes"}]}),
        ),
        ri(
            json!({"type": "reasoning", "summary": [{"type": "summary_text", "text": "run cargo"}]}),
        ),
        ri(
            json!({"type": "function_call", "call_id": "c1", "name": "shell", "arguments": "{\"cmd\":[\"cargo\",\"test\"]}"}),
        ),
        ri(
            json!({"type": "function_call_output", "call_id": "c1", "output": "{\"output\":\"ok 3 passed\"}"}),
        ),
        ri(
            json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Passou."}]}),
        ),
    ]);
    let v = read(&p, 200).unwrap();
    assert_eq!(kinds(&v), ["user", "thinking", "tool", "assistant"]);
    let t = &v["items"][2];
    assert_eq!(
        (
            t["detail"].as_str(),
            t["status"].as_str(),
            t["output"].as_str()
        ),
        (Some("cargo test"), Some("ok"), Some("ok 3 passed"))
    );
}

/// A long tool output never ships whole to the phone.
#[test]
fn long_output_is_clipped_on_a_char_boundary() {
    let big = "é".repeat(OUTPUT_CHARS + 10);
    let (_d, p) = session(&[
        msg("message", "assistant", json!([{"type": "toolCall", "id": "a", "name": "bash", "arguments": {}}])),
        json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "a", "content": big}}).to_string(),
    ]);
    let out = read(&p, 200).unwrap()["items"][0]["output"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(out.chars().count(), OUTPUT_CHARS + 1);
    assert!(out.ends_with('…'));
}

/// omp rewrites the title line in place; the last title wins and its icon glyph goes.
#[test]
fn title_is_read_without_its_icon_and_empty_titles_are_none() {
    let (_d, p) = session(&[
        json!({"type": "title", "title": "\u{f011c} MOBILE: Improve omp agents"}).to_string(),
        msg("message", "user", json!("oi")),
    ]);
    assert_eq!(title(&p).as_deref(), Some("MOBILE: Improve omp agents"));
    assert_eq!(read(&p, 10).unwrap()["title"], "MOBILE: Improve omp agents");
    let (_d2, p2) = session(&[json!({"type": "title", "title": ""}).to_string()]);
    assert_eq!(title(&p2), None);
    assert_eq!(title("/nope.jsonl"), None);
}

#[test]
fn limit_keeps_the_newest_items_and_says_so() {
    let lines: Vec<String> = (0..10)
        .map(|i| msg("message", "user", json!(format!("m{i}"))))
        .collect();
    let (_d, p) = session(&lines);
    let v = read(&p, 3).unwrap();
    assert_eq!(v["truncated"], true);
    let texts: Vec<&str> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["m7", "m8", "m9"]);
    assert!(read("/nope/missing.jsonl", 3).is_err());
}

/// Subagents are listed from the session dir: a report means done, a fresh transcript
/// A subagent that ended shows in its parent's timeline as a `result`, whether omp wrote
/// the `<task-result>` wrapper or only the `details.jobs[]` entry; a bash job is not one.
#[test]
fn async_results_become_result_items() {
    let (_d, p) = session(&[
        json!({"type": "custom_message", "customType": "async-result",
               "content": "<system-notice>\nBackground job Scout has completed.\n<task-result id=\"Scout\" agent=\"scout\" status=\"completed\" duration=\"27m20s\">\n<output>x</output>"})
        .to_string(),
        json!({"type": "custom_message", "customType": "async-result", "content": "done",
               "details": {"jobs": [
                   {"jobId": "Fixer", "type": "task", "status": "failed", "durationMs": 4200},
                   {"jobId": "bg_240", "type": "bash", "status": "completed", "durationMs": 9}]}})
        .to_string(),
        json!({"type": "custom_message", "customType": "atlas-context", "content": "ctx"}).to_string(),
    ]);
    let v = read(&p, 200).unwrap();
    assert_eq!(kinds(&v), ["result", "result"]);
    let it = &v["items"];
    assert_eq!(
        (
            it[0]["id"].as_str(),
            it[0]["status"].as_str(),
            it[0]["duration"].as_str()
        ),
        (Some("Scout"), Some("completed"), Some("27m20s"))
    );
    assert_eq!(
        (
            it[1]["id"].as_str(),
            it[1]["status"].as_str(),
            it[1]["duration"].as_str()
        ),
        (Some("Fixer"), Some("failed"), Some("4s"))
    );
    assert!(v["messages"].as_array().unwrap().is_empty());
}

#[test]
fn a_compaction_becomes_a_short_item() {
    let (_d, p) = session(&[
        json!({"type": "compaction", "summary": "long long summary", "shortSummary": "Mapped hostd",
               "firstKeptEntryId": "a", "tokensBefore": 9000})
        .to_string(),
        json!({"type": "compaction", "summary": "only the long one"}).to_string(),
    ]);
    let v = read(&p, 200).unwrap();
    assert_eq!(kinds(&v), ["compaction", "compaction"]);
    assert_eq!(v["items"][0]["text"], "Mapped hostd");
    assert_eq!(v["items"][1]["text"], "only the long one");
}

/// omp logs the intent of a call in `tool_execution_start`, after the call itself.
#[test]
fn a_tool_without_an_intent_takes_the_one_omp_logged_at_start() {
    let (_d, p) = session(&[
        msg(
            "message",
            "assistant",
            json!([
                {"type": "toolCall", "id": "a", "name": "bash", "arguments": {"command": "ls"}},
                {"type": "toolCall", "id": "b", "name": "read", "intent": "Own intent", "arguments": {"path": "x"}},
            ]),
        ),
        json!({"type": "custom", "customType": "tool_execution_start",
               "data": {"toolCallId": "a", "toolName": "bash", "intent": "Listing files"}})
        .to_string(),
        json!({"type": "custom", "customType": "tool_execution_start",
               "data": {"toolCallId": "b", "toolName": "read", "intent": "Logged intent"}})
        .to_string(),
    ]);
    let v = read(&p, 200).unwrap();
    assert_eq!(v["items"][0]["intent"], "Listing files");
    assert_eq!(v["items"][1]["intent"], "Own intent");
}

/// omp wakes a turn with a peer's message as a user turn: `<irc from agent>` behind an
/// optional marker. It is a card, never what the user typed; text around it is typed.
#[test]
fn irc_user_turns_become_irc_items() {
    let irc = "[Wait interrupted by message]\n<irc from=\"parent\" agent=\"Main\">\nFYI: use SCORE_TIER_LABEL\n</irc>";
    let plain = "<irc from=\"Scout\" agent=\"Scout\">pong</irc>";
    let typed = "olha <irc from=\"x\" agent=\"y\">isso</irc> aqui";
    let (_d, p) = session(&[
        msg("message", "user", json!(irc)),
        msg("message", "user", json!([{"type": "text", "text": plain}])),
        msg("message", "user", json!(typed)),
    ]);
    let v = read(&p, 200).unwrap();
    assert_eq!(kinds(&v), ["irc", "irc", "user"]);
    let it = &v["items"];
    assert_eq!(
        (
            it[0]["from"].as_str(),
            it[0]["agent"].as_str(),
            it[0]["text"].as_str()
        ),
        (
            Some("parent"),
            Some("Main"),
            Some("FYI: use SCORE_TIER_LABEL")
        )
    );
    assert_eq!(
        (it[1]["from"].as_str(), it[1]["text"].as_str()),
        (Some("Scout"), Some("pong"))
    );
    assert_eq!(it[2]["text"], typed);
    // Older phones read `messages`: only the typed turn is a user message there.
    assert_eq!(v["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn injected_system_blocks_become_notice_items() {
    let (_d, p) = session(&[
        msg(
            "message",
            "user",
            json!("<system-notice>\nBackground job X has completed.\n</system-notice>"),
        ),
        msg(
            "message",
            "user",
            json!([{"type": "text", "text": "<system-reminder>Plan mode is on</system-reminder>"}]),
        ),
        msg("message", "user", json!("oi")),
    ]);
    let v = read(&p, 200).unwrap();
    assert_eq!(kinds(&v), ["notice", "notice", "user"]);
    assert_eq!(v["items"][0]["text"], "Background job X has completed.");
    assert_eq!(v["items"][1]["text"], "Plan mode is on");
}

/// omp's advisor note carries a severity per note; without `details`, the tag has it.
#[test]
fn advisor_messages_carry_severity_and_unescaped_text() {
    let (_d, p) = session(&[
        json!({"type": "custom_message", "customType": "advisor", "content": "x",
               "details": {"notes": [{"note": "Ask the user first", "severity": "blocker"},
                                     {"note": "Nit: naming", "severity": "nit"}]}})
        .to_string(),
        json!({"type": "custom_message", "customType": "advisor",
               "content": "review...\n<advisory severity=\"concern\" turns_ago=\"6\" guidance=\"weigh\">\nrun `a &amp;&amp; b`\n</advisory>"})
        .to_string(),
        json!({"type": "custom_message", "customType": "advisor", "content": "no tag"}).to_string(),
    ]);
    let v = read(&p, 200).unwrap();
    assert_eq!(kinds(&v), ["advisor", "advisor", "advisor"]);
    let it = &v["items"];
    assert_eq!(
        (it[0]["severity"].as_str(), it[0]["text"].as_str()),
        (Some("blocker"), Some("Ask the user first"))
    );
    assert_eq!(it[1]["severity"], "nit");
    assert_eq!(
        (it[2]["severity"].as_str(), it[2]["text"].as_str()),
        (Some("concern"), Some("run `a && b`"))
    );
}

/// The root's title: omp's slot, else the session header, else the first real prompt;
/// never an irc/notice turn, never the assignment of a subagent transcript.
#[test]
fn title_falls_back_to_the_first_real_prompt_never_an_injection_or_an_assignment() {
    let (_d, p) = session(&[
        json!({"type": "title", "title": ""}).to_string(),
        json!({"type": "session", "id": "x"}).to_string(),
        msg(
            "message",
            "user",
            json!("<system-notice>boot</system-notice>"),
        ),
        msg(
            "message",
            "user",
            json!("<irc from=\"parent\" agent=\"Main\">psst</irc>"),
        ),
        msg(
            "message",
            "user",
            json!("  \nCorrige o sheet\nmais detalhes"),
        ),
    ]);
    assert_eq!(title(&p).as_deref(), Some("Corrige o sheet"));
    assert_eq!(read(&p, 10).unwrap()["title"], "Corrige o sheet");
    let long = "a".repeat(200);
    let (_d2, p2) = session(&[msg("message", "user", json!(long))]);
    assert_eq!(title(&p2).unwrap().chars().count(), TITLE_CHARS + 1);
    // A session header title wins over the prompt.
    let (_d3, p3) = session(&[
        json!({"type": "session", "id": "x", "title": "From header"}).to_string(),
        msg("message", "user", json!("prompt")),
    ]);
    assert_eq!(title(&p3).as_deref(), Some("From header"));
    // A subagent transcript's first user turn is its assignment: no title.
    let (_d4, p4) = session(&[
        json!({"type": "session", "id": "x", "parentSession": "/p.jsonl"}).to_string(),
        json!({"type": "session_init", "agent": "task", "task": "Complete assignment"}).to_string(),
        msg(
            "message",
            "user",
            json!("Complete assignment thoroughly: do X"),
        ),
    ]);
    assert_eq!(title(&p4), None);
    assert_eq!(read(&p4, 10).unwrap()["title"], Value::Null);
}
