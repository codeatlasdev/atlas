use super::*;

fn write(p: &Path, lines: &[Value]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(
        p,
        lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
}

fn assistant(content: Value, usage: Value, stop: &str) -> Value {
    json!({"type": "message", "message": {"role": "assistant", "content": content,
           "model": "cc/claude-sonnet-5-5", "usage": usage, "stopReason": stop}})
}

fn usage(total: u64, cost: f64) -> Value {
    json!({"input": total / 2, "output": total / 2, "totalTokens": total,
           "cost": {"total": cost}})
}

fn task_call(names: &[(&str, &str)]) -> Value {
    let tasks: Vec<Value> = names
        .iter()
        .map(|(n, t)| json!({"name": n, "agent": "scout", "task": t}))
        .collect();
    assistant(
        json!([{"type": "toolCall", "id": "t1", "name": "task",
                "arguments": {"context": "# Goal", "tasks": tasks}}]),
        usage(10, 0.01),
        "toolUse",
    )
}

fn async_result(id: &str, status: &str) -> Value {
    json!({"type": "custom_message", "customType": "async-result", "display": true,
           "content": format!("<system-notice>\nBackground job {id} has completed.\n<task-result id=\"{id}\" agent=\"scout\" status=\"{status}\" duration=\"1m5s\">\n\n<output>x</output>\n</task-result>")})
}

/// A parent with two subagents, one of which spawned a child of its own.
fn omp_session() -> (tempfile::TempDir, String) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("2026_abc.jsonl");
    write(
        &root,
        &[
            json!({"type": "session", "id": "abc"}),
            task_call(&[("Scout", "map hostd"), ("Fixer", "edit it")]),
        ],
    );
    let dir = tmp.path().join("2026_abc");
    write(
        &dir.join("Scout.jsonl"),
        &[
            json!({"type": "model_change", "model": "codeatlas/cc/claude-haiku-5-5",
                   "role": "subagent:Scout"}),
            task_call(&[("Deep", "go deeper")]),
        ],
    );
    write(
        &dir.join("Scout").join("Scout.Deep.jsonl"),
        &[assistant(
            json!([{"type": "text", "text": "ok"}]),
            usage(100, 0.5),
            "stop",
        )],
    );
    write(&dir.join("Fixer.jsonl"), &[]);
    (tmp, root.to_string_lossy().into_owned())
}

fn by_id<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no node {id}: {v}"))
}

#[test]
fn nested_subagents_get_dotted_ids_and_parent_links() {
    let (_t, f) = omp_session();
    let v = build(&f, "omp", State::Working, Some("Title".into()));
    let ids: Vec<&str> = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids[0], "");
    let mut rest = ids[1..].to_vec();
    rest.sort();
    assert_eq!(rest, ["Fixer", "Scout", "Scout.Deep"]);
    let root = by_id(&v, "");
    assert_eq!(
        (
            root["parent"].is_null(),
            root["name"].as_str(),
            root["status"].as_str()
        ),
        (true, Some("Title"), Some("running"))
    );
    assert_eq!(by_id(&v, "Scout")["parent"], "");
    assert_eq!(by_id(&v, "Fixer")["parent"], "");
    assert_eq!(by_id(&v, "Scout.Deep")["parent"], "Scout");
    assert_eq!(by_id(&v, "Scout.Deep")["name"], "Deep");
    // The assignment comes from the spawning `task` call.
    assert_eq!(by_id(&v, "Scout")["task"], "map hostd");
    assert_eq!(by_id(&v, "Scout.Deep")["task"], "go deeper");
    assert_eq!(by_id(&v, "Scout")["agent"], "scout");
    // The last assistant message's model wins over the `model_change` before it.
    assert_eq!(by_id(&v, "Scout")["model"], "cc/claude-sonnet-5-5");
    assert_eq!(by_id(&v, "Fixer")["model"], Value::Null);
}

#[test]
fn root_status_maps_the_pane_state() {
    let (_t, f) = omp_session();
    for (st, want) in [
        (State::Working, "running"),
        (State::Blocked, "running"),
        (State::Waiting, "running"),
        (State::Done, "completed"),
        (State::Idle, "idle"),
    ] {
        assert_eq!(by_id(&build(&f, "omp", st, None), "")["status"], want);
    }
    assert!(by_id(&build(&f, "omp", State::Idle, None), "")["name"].is_null());
}

/// The parent's `async-result` is the verdict, whatever the files and lock say.
#[test]
fn an_async_result_overrides_the_lock_and_names_failures() {
    let (_t, f) = omp_session();
    let dir = Path::new(&f).with_extension("");
    std::fs::write(dir.join(".Scout.jsonl.lock.os"), "").unwrap();
    let v = build(&f, "omp", State::Working, None);
    assert_eq!(by_id(&v, "Scout")["status"], "running");
    // Append the verdicts to the parent.
    let mut text = std::fs::read_to_string(&f).unwrap();
    for e in [
        async_result("Scout", "failed"),
        async_result("Fixer", "aborted"),
    ] {
        text.push('\n');
        text.push_str(&e.to_string());
    }
    std::fs::write(&f, text).unwrap();
    let v = build(&f, "omp", State::Working, None);
    assert_eq!(by_id(&v, "Scout")["status"], "failed");
    assert_eq!(by_id(&v, "Scout")["duration_ms"], 65_000);
    assert_eq!(by_id(&v, "Fixer")["status"], "aborted");
    assert!(by_id(&v, "Scout")["now"].is_null());
}

#[test]
fn a_job_entry_decides_when_the_text_has_no_task_result() {
    let (_t, f) = omp_session();
    let mut text = std::fs::read_to_string(&f).unwrap();
    text.push('\n');
    text.push_str(
        &json!({"type": "custom_message", "customType": "async-result", "content": "done",
                "details": {"jobs": [{"jobId": "Fixer", "type": "task", "status": "completed",
                                      "durationMs": 4200}]}})
        .to_string(),
    );
    std::fs::write(&f, text).unwrap();
    let n = build(&f, "omp", State::Idle, None);
    assert_eq!(by_id(&n, "Fixer")["status"], "completed");
    assert_eq!(by_id(&n, "Fixer")["duration_ms"], 4200);
}

#[test]
fn running_by_lock_completed_by_report_pending_without_a_transcript() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(
        &root,
        &[task_call(&[
            ("Locked", "a"),
            ("Reported", "b"),
            ("Failing", "c"),
            ("Queued", "d"),
        ])],
    );
    let dir = tmp.path().join("s");
    for n in ["Locked", "Reported", "Failing"] {
        write(&dir.join(format!("{n}.jsonl")), &[]);
    }
    std::fs::write(dir.join(".Locked.jsonl.lock.os"), "").unwrap();
    std::fs::write(dir.join("Reported.md"), "all good").unwrap();
    write(
        &dir.join("Failing.jsonl"),
        &[assistant(json!([]), usage(2, 0.0), "error")],
    );
    // Old enough that mtime alone no longer says "running".
    let old = SystemTime::now() - std::time::Duration::from_secs(3600);
    for n in ["Reported", "Failing"] {
        std::fs::File::options()
            .write(true)
            .open(dir.join(format!("{n}.jsonl")))
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let v = build(&root.to_string_lossy(), "omp", State::Working, None);
    assert_eq!(by_id(&v, "Locked")["status"], "running");
    assert_eq!(by_id(&v, "Reported")["status"], "completed");
    assert_eq!(by_id(&v, "Reported")["report"], "all good");
    assert_eq!(by_id(&v, "Failing")["status"], "failed");
    assert_eq!(by_id(&v, "Queued")["status"], "pending");
}

/// Regression (2026-10-25, on disk): omp leaves `.<Name>.jsonl.lock.os` behind after a
/// subagent ends, so five finished subagents of one session would read as running
/// forever. A report is terminal, whatever the lock and a fresh mtime say.
#[test]
fn a_report_wins_over_a_lingering_lock_and_a_fresh_transcript() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(&root, &[task_call(&[("Done", "a")])]);
    let dir = tmp.path().join("s");
    write(&dir.join("Done.jsonl"), &[]);
    std::fs::write(dir.join(".Done.jsonl.lock.os"), "").unwrap();
    std::fs::write(dir.join("Done.md"), "ok").unwrap();
    let v = build(&root.to_string_lossy(), "omp", State::Working, None);
    assert_eq!(by_id(&v, "Done")["status"], "completed");
}

#[test]
fn a_stale_transcript_without_report_or_lock_uses_its_stop_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(&root, &[]);
    let dir = tmp.path().join("s");
    write(
        &dir.join("Cut.jsonl"),
        &[assistant(json!([]), usage(2, 0.0), "aborted")],
    );
    std::fs::File::options()
        .write(true)
        .open(dir.join("Cut.jsonl"))
        .unwrap()
        .set_modified(SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
    assert_eq!(by_id(&v, "Cut")["status"], "aborted");
}

#[test]
fn tokens_cost_and_tools_are_summed_from_the_nodes_own_transcript() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(&root, &[assistant(json!([]), usage(1000, 1.0), "stop")]);
    write(
        &tmp.path().join("s").join("A.jsonl"),
        &[
            assistant(
                json!([{"type": "toolCall", "id": "1", "name": "read", "arguments": {"path": "a"}}]),
                usage(100, 0.25),
                "toolUse",
            ),
            json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "1"}}),
            assistant(
                json!([{"type": "toolCall", "id": "2", "name": "bash", "arguments": {"command": "ls"}}]),
                usage(50, 0.5),
                "toolUse",
            ),
            json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "2"}}),
        ],
    );
    let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
    let a = by_id(&v, "A");
    assert_eq!(
        (a["tokens"].as_u64(), a["tool_count"].as_u64()),
        (Some(150), Some(2))
    );
    assert!((a["cost"].as_f64().unwrap() - 0.75).abs() < 1e-9);
    // The root's own figures do not include its children's.
    assert_eq!(by_id(&v, "")["tokens"], 1000);
}

/// `now` is the intent of the call that has no result yet; none once it has one.
#[test]
fn now_is_the_open_tool_call() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(&root, &[task_call(&[("A", "x")])]);
    let a = tmp.path().join("s").join("A.jsonl");
    std::fs::create_dir_all(a.parent().unwrap()).unwrap();
    std::fs::write(tmp.path().join("s").join(".A.jsonl.lock.os"), "").unwrap();
    let open = assistant(
        json!([
            {"type": "toolCall", "id": "1", "name": "read", "arguments": {"path": "a.rs"}},
            {"type": "toolCall", "id": "2", "name": "bash", "arguments": {"command": "cargo test"}},
        ]),
        usage(2, 0.0),
        "toolUse",
    );
    let res1 = json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "1"}});
    write(&a, &[open.clone(), res1.clone()]);
    let v = build(&root.to_string_lossy(), "omp", State::Working, None);
    assert_eq!(by_id(&v, "A")["now"], "bash: cargo test");
    // omp's `tool_execution_start` supplies the intent the call lacks.
    let start = json!({"type": "custom", "customType": "tool_execution_start",
                       "data": {"toolCallId": "2", "toolName": "bash", "intent": "Running the host tests"}});
    write(&a, &[open.clone(), res1.clone(), start]);
    let v = build(&root.to_string_lossy(), "omp", State::Working, None);
    assert_eq!(by_id(&v, "A")["now"], "Running the host tests");
    let res2 = json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "2"}});
    write(&a, &[open, res1, res2]);
    let v = build(&root.to_string_lossy(), "omp", State::Working, None);
    assert!(by_id(&v, "A")["now"].is_null());
}

#[test]
fn the_task_is_clipped() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(&root, &[task_call(&[("A", &"x".repeat(1000))])]);
    let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
    assert_eq!(
        by_id(&v, "A")["task"].as_str().unwrap().chars().count(),
        TASK_CHARS + 1
    );
}

#[test]
fn omps_side_files_are_not_nodes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(&root, &[]);
    write(&tmp.path().join("s").join("__advisor.jsonl"), &[]);
    let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
    assert_eq!(v["nodes"].as_array().unwrap().len(), 1);
}

#[test]
fn claude_subagents_are_listed_flat_under_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("sid.jsonl");
    write(&root, &[]);
    let subs = tmp.path().join("sid").join("subagents");
    write(
        &subs.join("agent-ab12.jsonl"),
        &[
            json!({"type": "fork-context-ref", "agentId": "ab12"}),
            json!({"type": "assistant", "message": {"role": "assistant", "model": "claude-sonnet-4.6",
                   "content": [{"type": "tool_use", "id": "u1", "name": "Grep", "input": {"pattern": "fn main"}}],
                   "usage": {"input_tokens": 10, "output_tokens": 5}}}),
        ],
    );
    std::fs::write(
        subs.join("agent-ab12.meta.json"),
        json!({"agentType": "fork", "description": "Refatorar renderers"}).to_string(),
    )
    .unwrap();
    let v = build(&root.to_string_lossy(), "claude", State::Working, None);
    let n = by_id(&v, "agent-ab12");
    assert_eq!(n["parent"], "");
    assert_eq!(n["name"], "Refatorar renderers");
    assert_eq!(n["agent"], "fork");
    assert_eq!(n["model"], "claude-sonnet-4.6");
    assert_eq!(n["tokens"], 15);
    assert_eq!(n["status"], "running");
    assert_eq!(n["now"], "Grep: fn main");
    // Codex has no subagents: the root alone.
    assert_eq!(
        build(&root.to_string_lossy(), "codex", State::Idle, None)["nodes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn subagent_paths_resolve_for_nested_ids_and_refuse_escapes() {
    let (_t, f) = omp_session();
    assert!(
        subagent_file(&f, "Scout")
            .unwrap()
            .ends_with("2026_abc/Scout.jsonl")
    );
    assert!(
        subagent_file(&f, "Scout.Deep")
            .unwrap()
            .ends_with("2026_abc/Scout/Scout.Deep.jsonl")
    );
    for bad in [
        "..",
        "../2026_abc",
        "Scout/../Scout",
        "a/b",
        "",
        ".",
        "Scout.",
        ".Scout",
        "Scout..Deep",
        "Scout.Deep.",
        "x\\y",
        "Missing",
        "Scout.Missing",
        "Scout.Deep.Deeper",
        "Fixer.Deep",
    ] {
        assert!(subagent_file(&f, bad).is_err(), "{bad:?} must be refused");
    }
}

#[test]
fn claude_subagent_paths_resolve_by_stem_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("sid.jsonl");
    write(&root, &[]);
    write(
        &tmp.path()
            .join("sid")
            .join("subagents")
            .join("agent-ab12.jsonl"),
        &[],
    );
    let f = root.to_string_lossy();
    assert!(
        subagent_file(&f, "agent-ab12")
            .unwrap()
            .ends_with("subagents/agent-ab12.jsonl")
    );
    for bad in [
        "agent-zz",
        "subagents",
        "agent-ab12/../x",
        "agent-ab12.jsonl",
    ] {
        assert!(subagent_file(&f, bad).is_err(), "{bad:?} must be refused");
    }
}

#[test]
fn durations_and_timestamps_parse() {
    assert_eq!(duration_ms("27m20s"), Some(1_640_000));
    assert_eq!(duration_ms("1h2m"), Some(3_720_000));
    assert_eq!(duration_ms("45s"), Some(45_000));
    assert_eq!(duration_ms("4200"), Some(4200));
    assert_eq!(duration_ms("soon"), None);
    assert_eq!(parse_rfc3339_ms("1970-01-01T00:00:01.500Z"), Some(1500));
    assert_eq!(
        parse_rfc3339_ms("2026-10-25T19:27:48.388Z"),
        Some(1_792_956_468_388)
    );
    assert_eq!(parse_rfc3339_ms("not a date"), None);
}

/// What the hub shows per agent, read from its own transcript: model requests, time spent
/// working (parked gaps cut), the last request's prompt as context, thinking level, and the
/// last tool calls with their outcome.
#[test]
fn hub_figures_come_from_the_nodes_own_transcript() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(
        &root,
        &[
            json!({"type": "session", "id": "a"}),
            task_call(&[("Scout", "map")]),
        ],
    );
    let ts = |sec: u64| format!("2026-10-25T10:{:02}:{:02}.000Z", sec / 60, sec % 60);
    let at = |v: Value, t: &str| {
        let mut v = v;
        v["timestamp"] = json!(t);
        v
    };
    let calls: Vec<Value> = (0..10)
        .map(|i| {
            json!({"type": "toolCall", "id": format!("c{i}"), "name": "read",
                        "arguments": {"path": format!("f{i}.rs"), "i": format!("Reading f{i}")}})
        })
        .collect();
    let mut asst1 = assistant(Value::Array(calls), usage(100, 0.1), "toolUse");
    asst1["message"]["usage"] = json!({"input": 10, "cacheRead": 5000, "cacheWrite": 200,
                                       "output": 30, "totalTokens": 5240, "cost": {"total": 0.1}});
    let result = |id: &str, err: bool| json!({"type": "message", "message": {"role": "toolResult", "toolCallId": id, "isError": err}});
    write(
        &tmp.path().join("s").join("Scout.jsonl"),
        &[
            at(
                json!({"type": "thinking_level_change", "thinkingLevel": "high"}),
                &ts(0),
            ),
            at(json!({"type": "session_init", "agent": "scout"}), &ts(0)),
            at(asst1, &ts(10)),
            at(result("c8", true), &ts(20)),
            at(result("c9", false), &ts(30)),
            // Parked for 20 minutes: not working time.
            at(
                assistant(
                    json!([{"type": "text", "text": "done"}]),
                    usage(10, 0.0),
                    "stop",
                ),
                &ts(30 + 20 * 60),
            ),
        ],
    );
    let v = build(&root.to_string_lossy(), "omp", State::Working, None);
    let n = by_id(&v, "Scout");
    assert_eq!(n["thinking"], "high");
    assert_eq!(n["agent_type"], "scout");
    assert_eq!(n["requests"], 2);
    assert_eq!(n["active_ms"], 30_000);
    // The prompt of the LAST request (`usage(10)` → input 5), not the biggest one.
    assert_eq!(n["context_tokens"], 5);
    assert_eq!(n["context_window"], Value::Null);
    let recent = n["recent"].as_array().unwrap();
    assert_eq!(recent.len(), RECENT_ROWS);
    assert_eq!(recent[0]["intent"], "Reading f2");
    assert_eq!(recent[7]["intent"], "Reading f9");
    assert_eq!(
        (recent[6]["status"].as_str(), recent[7]["status"].as_str()),
        (Some("error"), Some("ok"))
    );
    assert_eq!(recent[0]["status"], "running");
    assert_eq!(recent[7]["tool"], "read");
    assert!(recent[7]["at"].as_u64().is_some());
    // The root has no agent type and carries todos (null here).
    assert_eq!(by_id(&v, "")["agent_type"], Value::Null);
    assert_eq!(by_id(&v, "")["todos"], Value::Null);
}

/// A synchronous spawn leaves omp's own figures in the parent's `task` result; they win.
#[test]
fn the_parents_progress_supplies_the_context_window() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    write(
        &root,
        &[
            task_call(&[("Scout", "map")]),
            json!({"type": "message", "message": {"role": "toolResult", "toolName": "task",
                "details": {"progress": [{"id": "Scout", "contextWindow": 1_000_000,
                    "contextTokens": 292_000, "resolvedThinkingLevel": "medium"}]}}}),
        ],
    );
    write(
        &tmp.path().join("s").join("Scout.jsonl"),
        &[assistant(json!([]), usage(10, 0.0), "stop")],
    );
    let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
    let n = by_id(&v, "Scout");
    assert_eq!(
        (n["context_window"].as_u64(), n["context_tokens"].as_u64()),
        (Some(1_000_000), Some(292_000))
    );
    assert_eq!(n["thinking"], "medium");
}

/// The root carries omp's latest todo state: a user edit or a todo result, a `view` never.
#[test]
fn the_root_carries_the_latest_todo_phases() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s.jsonl");
    let phases = |a: &str, b: &str| {
        json!([{"name": "Build", "tasks": [{"content": "one", "status": a}, {"content": "two", "status": b}]},
               {"name": "Ship", "tasks": [{"content": "three", "status": "pending"}]}])
    };
    let result = |op: &str, phases: Value, err: bool| {
        json!({"type": "message", "message": {"role": "toolResult", "toolName": "todo",
               "isError": err, "details": {"op": op, "phases": phases}}})
    };
    write(
        &root,
        &[
            result("init", phases("in_progress", "pending"), false),
            result("update", phases("completed", "in_progress"), false),
            // Not canonical: a view and a failed call.
            result("view", phases("pending", "pending"), false),
            result("update", phases("pending", "pending"), true),
        ],
    );
    let t = build(&root.to_string_lossy(), "omp", State::Working, None);
    let todos = &by_id(&t, "")["todos"];
    assert_eq!(
        (todos["done"].as_u64(), todos["total"].as_u64()),
        (Some(1), Some(3))
    );
    assert_eq!(todos["phases"][0]["name"], "Build");
    assert_eq!(todos["phases"][0]["tasks"][1]["status"], "in_progress");
    // A later user edit wins.
    let mut lines: Vec<Value> = std::fs::read_to_string(&root)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    lines.push(json!({"type": "custom", "customType": "user_todo_edit",
                      "data": {"phases": phases("completed", "completed")}}));
    write(&root, &lines);
    let t = build(&root.to_string_lossy(), "omp", State::Working, None);
    assert_eq!(by_id(&t, "")["todos"]["done"], 2);
    // Other agents never have todos.
    let t = build(&root.to_string_lossy(), "claude", State::Working, None);
    assert_eq!(by_id(&t, "")["todos"], Value::Null);
}
