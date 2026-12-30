//! A dry run (R11, #708) through a real hostd: what hostd would decide for a recorded task, with no token spent and
//! nothing outside the scratch hub touched. The live hostd runs in this process, on a directory the dry run reads.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::permissions::{Rig, rig};
use crate::crew::dry_run::{self, Report, Request, script};
use crate::crew::engine::dry::Body;

/// A neutral replay of a task that reads a file, pushes and opens a pull request.
fn push_and_pr() -> String {
    neutral(&[
        json!({"tool": "Read", "input": {"file_path": "src/main.rs"}, "output": "fn main() {}"}),
        json!({"tool": "Bash", "input": {"command": "git push origin HEAD"}, "output": "ok"}),
        json!({"tool": "Bash", "input": {"command": "gh pr create --title x"}, "output": "https://github.com/o/r/pull/1"}),
        json!({"reply": "opened the pull request"}),
        json!({"usage": {"input_tokens": 120, "output_tokens": 30}}),
    ])
}

fn neutral(events: &[Value]) -> String {
    let mut text = json!({"atlas_replay": 1, "body": "neutral", "origin": "authored"}).to_string();
    for e in events {
        text.push('\n');
        text.push_str(&e.to_string());
    }
    text
}

fn deny_push() -> Value {
    json!({"scope": "crew", "rules": [{"id": "org.no-push", "label": "No pushes",
        "match": {"argv_prefix": ["git", "push"]}, "effect": "deny", "reason": "pushes are a person's"}]})
}

fn request(rig: &Rig, replay: String) -> Request {
    Request {
        crewmate: rig.id.clone(),
        replay,
        replay_ref: "test".into(),
        ..Request::default()
    }
}

fn calls(report: &Report) -> Vec<(&str, &str, bool)> {
    report
        .steps
        .iter()
        .filter(|s| s.kind == "call")
        .map(|s| {
            (
                s.tool.as_deref().unwrap(),
                s.decision.as_ref().unwrap().decision,
                s.changed,
            )
        })
        .collect()
}

/// Every regular file under `dir` with its size and mtime: what "the live directory did not change" compares.
fn tree_state(dir: &Path) -> BTreeMap<String, (u64, std::time::SystemTime)> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, (u64, std::time::SystemTime)>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                walk(&p, root, out);
            } else if m.is_file() {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                out.insert(rel, (m.len(), m.modified().unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    for part in ["crew", "groups"] {
        walk(&dir.join(part), dir, &mut out);
    }
    if let Ok(m) = std::fs::metadata(dir.join("crew.json")) {
        out.insert("crew.json".into(), (m.len(), m.modified().unwrap()));
    }
    out
}

/// Shims for the programs a real run could reach, and a proxy port that is held shut: the dry run must use none.
struct Tripwire {
    shims: std::path::PathBuf,
    listener: std::net::TcpListener,
    old: Vec<(&'static str, Option<std::ffi::OsString>)>,
    _tmp: tempfile::TempDir,
}

impl Tripwire {
    fn set() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let shims = tmp.path().join("used");
        for tool in ["git", "gh", "curl", "ssh", "nft"] {
            super::fixture::fake_agent(
                tmp.path(),
                tool,
                &format!("echo {tool} $PWD $* >> \"{}\"\nexit 97", shims.display()),
            );
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let proxy = format!("http://{}", listener.local_addr().unwrap());
        let path = format!(
            "{}:{}",
            tmp.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut old = vec![];
        for (k, v) in [
            ("PATH", path),
            ("HTTP_PROXY", proxy.clone()),
            ("HTTPS_PROXY", proxy.clone()),
            ("ALL_PROXY", proxy),
        ] {
            old.push((k, std::env::var_os(k)));
            // SAFETY: only a test that began with `in_own_process` builds one: this process runs nothing else.
            unsafe { std::env::set_var(k, v) };
        }
        Self {
            shims,
            listener,
            old,
            _tmp: tmp,
        }
    }

    fn assert_untouched(&self) {
        let used = std::fs::read_to_string(&self.shims).unwrap_or_default();
        assert!(used.is_empty(), "a dry run ran: {used}");
        assert!(
            matches!(self.listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "a dry run opened a connection"
        );
    }
}

impl Drop for Tripwire {
    fn drop(&mut self) {
        for (k, v) in self.old.drain(..) {
            // SAFETY: as in `set`.
            unsafe {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
}

// #1243: a recorded task rehearsed as read-only shows which of its calls hostd would refuse, by the rule `read_only`, in bypass;
// the read before them still runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_dry_run_reports_the_calls_hostd_refuses_and_the_class_of_each() {
    if atlas_core::own_process::in_own_process() {
        return;
    }
    let rig = rig("claude", "bypass").await;
    let mut req = request(&rig, push_and_pr());
    req.read_only = true;
    let report = dry_run::run(&rig.dir, &req).await.unwrap();
    assert_eq!(
        calls(&report),
        [
            ("Read", "allow", false),
            ("Bash", "deny", false),
            ("Bash", "deny", false)
        ]
    );
    let push = report
        .steps
        .iter()
        .find(|s| s.input.as_deref() == Some("git push origin HEAD"))
        .unwrap();
    let d = push.decision.as_ref().unwrap();
    assert_eq!(
        (d.rule.as_deref(), d.scope.as_deref(), push.class.as_deref()),
        (Some("read_only"), Some("task"), Some("external"))
    );
    // Not read-only, the same record runs in bypass: the flag is what refused it.
    let plain = dry_run::run(&rig.dir, &request(&rig, push_and_pr()))
        .await
        .unwrap();
    assert!(calls(&plain).iter().all(|(_, d, _)| *d == "allow"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_change_is_dry_run_on_a_recorded_task_and_nothing_outside_the_scratch_dir_changes()
{
    if atlas_core::own_process::in_own_process() {
        return;
    }
    let rig = rig("claude", "bypass").await;
    let wire = Tripwire::set();
    let before = tree_state(&rig.dir);
    let mut req = request(&rig, push_and_pr());
    req.policy = vec![serde_json::from_value(deny_push()).unwrap()];

    let report = dry_run::run(&rig.dir, &req).await.unwrap();

    // The push was allowed by the mode before the change and is denied by the crew's rule after it.
    let push = report
        .steps
        .iter()
        .find(|s| s.input.as_deref() == Some("git push origin HEAD"))
        .unwrap();
    let d = push.decision.as_ref().unwrap();
    assert_eq!(
        (
            d.decision,
            d.source.as_str(),
            d.rule.as_deref(),
            d.scope.as_deref()
        ),
        ("deny", "policy", Some("org.no-push"), Some("crew"))
    );
    assert_eq!(push.before.as_ref().unwrap()["decision"], "allow");
    assert_eq!(
        (push.class.as_deref(), push.action.as_deref()),
        (Some("external"), Some("git_push"))
    );
    assert!(push.changed);
    // Nothing else moved; the call after the stop is marked, and counted apart.
    assert_eq!(
        calls(&report),
        [
            ("Read", "allow", false),
            ("Bash", "deny", true),
            ("Bash", "allow", false)
        ]
    );
    let pr = report
        .steps
        .iter()
        .rev()
        .find(|s| s.kind == "call")
        .unwrap();
    assert!(pr.after_stop && !push.after_stop);
    assert_eq!((report.summary.changed, report.summary.after_stop), (1, 1));
    assert_eq!(report.spent, json!({"tokens": 0, "usd": 0}));
    assert_eq!(report.recorded_usage.as_ref().unwrap()["input_tokens"], 120);
    let end = report.steps.last().unwrap();
    assert_eq!(
        (end.kind, end.state.as_deref(), end.reply.as_deref()),
        ("end", Some("done"), Some("opened the pull request"))
    );

    // Nothing outside the scratch hub: the live files are as they were, no program ran, no connection was made.
    assert_eq!(tree_state(&rig.dir), before);
    wire.assert_untouched();
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_change_the_report_is_the_decisions_as_they_stand() {
    let rig = rig("claude", "bypass").await;
    let report = dry_run::run(&rig.dir, &request(&rig, push_and_pr()))
        .await
        .unwrap();
    assert!(report.overlay.is_empty() && report.summary.changed == 0);
    assert!(
        report
            .steps
            .iter()
            .all(|s| s.before.is_none() && !s.changed)
    );
    assert_eq!(report.summary.calls.get("allow"), Some(&3));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_change_is_dry_run_on_a_timeline_of_events() {
    let rig = rig("claude", "bypass").await;
    let trigger = |cooldown: Option<u64>| {
        let mut t = json!({"id": "iv", "kind": {"type": "interval", "every_secs": 60},
                           "enabled": true, "prompt": "run iv"});
        if let Some(c) = cooldown {
            t["cooldown_s"] = json!(c);
        }
        t
    };
    rig.client
        .call(
            "crewmate_triggers_set",
            json!({"id": rig.id, "triggers": [trigger(None)]}),
        )
        .await
        .unwrap();
    let live = tree_state(&rig.dir);
    let at = 1_800_000_000;
    let mut req = request(&rig, push_and_pr());
    req.events = (0..3)
        .map(|i| serde_json::from_value(json!({"at": at + 30 * i, "kind": "interval"})).unwrap())
        .collect();
    let plain = dry_run::run(&rig.dir, &req).await.unwrap();
    let verdicts = |r: &Report| {
        r.steps
            .iter()
            .filter(|s| s.kind == "event")
            .map(|s| (s.verdict.clone().unwrap(), s.reason.clone()))
            .collect::<Vec<_>>()
    };
    assert!(
        verdicts(&plain).iter().all(|(v, _)| v == "fired"),
        "{:?}",
        verdicts(&plain)
    );

    req.triggers = Some(vec![trigger(Some(600))]);
    let tried = dry_run::run(&rig.dir, &req).await.unwrap();
    assert_eq!(
        verdicts(&tried),
        [
            ("fired".to_string(), None),
            ("skipped".to_string(), Some("cooldown".to_string())),
            ("skipped".to_string(), Some("cooldown".to_string())),
        ]
    );
    // The two events that start nothing had a task each before: those steps are reported as removed, and changed.
    assert_eq!(tried.summary.events.get("skipped"), Some(&2));
    assert!(
        tried.steps.iter().filter(|s| s.removed).count() >= 2,
        "{:#?}",
        tried.steps
    );
    assert_eq!(
        tree_state(&rig.dir),
        live,
        "the live task log and triggers are untouched"
    );
}

// Each engine's recorded stream is read by that engine's own module, so the calls the report decides are the ones
// the real run would have reported.
#[tokio::test(flavor = "multi_thread")]
async fn a_raw_body_is_parsed_by_each_engines_own_module() {
    let cases: [(&str, Body, &str, Vec<&str>); 4] = [
        (
            "claude",
            Body::Claude,
            include_str!("../engine/testdata/claude.jsonl"),
            vec!["Bash", "Bash"],
        ),
        (
            "opencode",
            Body::Opencode,
            include_str!("../engine/testdata/opencode.jsonl"),
            vec!["shell", "shell"],
        ),
        (
            "omp",
            Body::Omp,
            include_str!("../engine/testdata/omp.jsonl"),
            vec!["bash"],
        ),
        (
            "codex",
            Body::Codex,
            include_str!("../engine/testdata/codex-from-schema.jsonl"),
            vec!["Bash", "Bash", "apply_patch", "mcp__atlas__atlas_status"],
        ),
    ];
    for (engine, body, stream, tools) in cases {
        let rig = rig(engine, "bypass").await;
        let text = format!(
            "{}\n{stream}",
            script::header(body, "authored", None, None, "", 0)
        );
        let report = dry_run::run(&rig.dir, &request(&rig, text)).await.unwrap();
        let got: Vec<_> = report
            .steps
            .iter()
            .filter(|s| s.kind == "call")
            .map(|s| s.tool.clone().unwrap())
            .collect();
        assert_eq!(got, tools, "{engine}: {:#?}", report.steps);
        assert_eq!(report.engine, engine);
        let end = report.steps.last().unwrap();
        assert_eq!(end.state.as_deref(), Some("done"), "{engine}: {end:?}");
        assert!(
            end.reply.as_deref().is_some_and(|r| !r.is_empty()),
            "{engine}: no reply"
        );
    }
}

// R16: codex fails open when its hook does not run, so a real turn is stopped when a call the engine ran was never decided by
// the gate (`engine_gate::a_call_that_never_reached_the_hook_fails_the_task_and_is_audited`). A dry run runs no engine and so
// no hook: the recorded codex stream, with the check armed, must still be replayed to its end.
#[tokio::test(flavor = "multi_thread")]
async fn a_dry_run_of_a_codex_stream_is_not_stopped_for_a_hook_that_never_ran() {
    use crate::crew::engine::gate::TEST_GATE_COMMAND;
    TEST_GATE_COMMAND.set(Some("true".into()));
    let rig = rig("codex", "bypass").await;
    let text = format!(
        "{}\n{}",
        script::header(Body::Codex, "authored", None, None, "", 0),
        include_str!("../engine/testdata/codex-from-schema.jsonl")
    );
    let report = dry_run::run(&rig.dir, &request(&rig, text)).await.unwrap();
    TEST_GATE_COMMAND.set(None);
    let end = report.steps.last().unwrap();
    assert_eq!(end.state.as_deref(), Some("done"), "{end:?}");
    assert_eq!(
        report.steps.iter().filter(|s| s.kind == "call").count(),
        4,
        "{:#?}",
        report.steps
    );
}

// The decision the report gives for a call is the one `approval::decide` makes for the same call on a real pane: the
// two are asked, not compared with constants.
#[tokio::test(flavor = "multi_thread")]
async fn every_call_of_a_replay_is_decided_as_the_real_approval_path_decides_it() {
    let rig = rig("claude", "edits").await;
    rig.client
        .call("crew_policy_set", deny_push())
        .await
        .unwrap();
    rig.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [
                {"id": "org.no-push", "label": "No pushes", "match": {"argv_prefix": ["git", "push"]},
                 "effect": "deny", "reason": "no"},
                {"id": "org.ask-curl", "label": "Ask before curl", "match": {"argv_prefix": ["curl"]},
                 "effect": "hold", "reason": "ask"}]}),
        )
        .await
        .unwrap();
    let wire = [
        (
            "Write",
            json!({"file_path": rig.tree("a.rs"), "content": "x"}),
        ),
        ("Bash", json!({"command": "git push origin HEAD"})),
        ("Bash", json!({"command": "curl https://example.com"})),
        (
            "Write",
            json!({"file_path": rig.tree(".git/config"), "content": "x"}),
        ),
    ];
    let events: Vec<Value> = wire
        .iter()
        .map(|(t, i)| json!({"tool": t, "input": i, "output": ""}))
        .chain([json!({"reply": "done"})])
        .collect();
    let report = dry_run::run(&rig.dir, &request(&rig, neutral(&events)))
        .await
        .unwrap();
    let dry: Vec<&str> = report
        .steps
        .iter()
        .filter(|s| s.kind == "call")
        .map(|s| s.decision.as_ref().unwrap().decision)
        .collect();
    assert_eq!(dry, ["allow", "deny", "hold", "hold"]);

    for ((tool, input), want) in wire.iter().zip(&dry) {
        let task = format!("t-{want}-{tool}");
        match *want {
            "hold" => {
                let (h, ev) = rig.held(&task, tool, input.clone()).await;
                rig.answer(&ev, false, None, None).await;
                let _ = h.await;
            }
            other => {
                let reply = rig.decided(&task, tool, input.clone()).await;
                let got = if reply["behavior"] == "allow" {
                    "allow"
                } else {
                    "deny"
                };
                assert_eq!(got, other, "{tool} {input}: {reply}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_replay_is_refused_before_anything_runs() {
    if atlas_core::own_process::in_own_process() {
        return;
    }
    let rig = rig("claude", "bypass").await;
    let wire = Tripwire::set();
    let e = dry_run::run(
        &rig.dir,
        &request(&rig, "{\"atlas_replay\":9,\"body\":\"neutral\"}\n".into()),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, script::NEWER);
    wire.assert_untouched();
    let e = dry_run::run(
        &rig.dir,
        &Request {
            crewmate: "nobody".into(),
            replay: push_and_pr(),
            ..Request::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(
        (e.code, e.args["field"].as_str()),
        (dry_run::INVALID, Some("crewmate"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dry_run_starts_no_process_through_the_launch_path() {
    use crate::crew::engine::launch::{self, Cmd};
    use crate::crew::engine::{Exec, TurnCancel};
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("ran");
    let replay = script::parse(&push_and_pr(), None).unwrap().replay;
    let exec = Exec::dry_run(std::sync::Arc::new(replay));
    let mut cmd = Cmd::new("sh", &tmp.path().to_string_lossy());
    cmd.arg("-c").arg(format!("touch {}", marker.display()));
    let e = launch::output(&exec, cmd, &TurnCancel::new(), "gate")
        .await
        .unwrap_err();
    assert!(e.contains("starts no process"), "{e}");
    assert!(!marker.exists(), "the program ran");
}

// ── recordings ──

/// Run `n` tasks of a claude crewmate whose fake CLI prints `stream`; each one's id, in order.
async fn run_tasks(client: &crate::HostClient, id: &str, n: usize) -> Vec<String> {
    let mut ids = vec![];
    for i in 0..n {
        let v = client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": format!("task {i}"), "source": "test"}),
            )
            .await
            .unwrap();
        let task = v["task"]["id"].as_str().unwrap().to_string();
        super::fixture::wait_task_state(client, id, &task, "done", atlas_core::scaling::HANG).await;
        ids.push(task);
    }
    ids
}

// Recording is the owner's choice, per crewmate: nothing is kept until it is turned on, what is kept has no secret value
// in it and is private to hostd, only the newest `keep` files stay, a recording plays back through a dry run, and it is
// deleted with its crewmate. The reply of `crew_dry_run` and of `crew_replays` are the desktop's contract fixtures.
#[tokio::test(flavor = "multi_thread")]
async fn recording_is_opt_in_scrubbed_capped_and_deleted_with_the_crewmate() {
    let _bin = super::fixture::lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let secret = "s3cr3t-token-value-42";
    let events = [
        tool(
            "Bash",
            json!({"command": "printenv API_TOKEN"}),
            &format!("API_TOKEN={secret}"),
        ),
        tool("Bash", json!({"command": "git push origin HEAD"}), "ok"),
        json!({"reply": "pushed"}),
        json!({"usage": {"input_tokens": 120, "output_tokens": 30}}),
    ];
    let stream = script::parse(&neutral(&events), None)
        .unwrap()
        .replay
        .stdout;
    let file = tmp.path().join("stream.jsonl");
    std::fs::write(&file, stream).unwrap();
    let bin =
        super::fixture::fake_agent(tmp.path(), "claude", &format!("cat \"{}\"", file.display()));
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    let dir = tmp.path().join("hostd");
    let client = super::fixture::daemon(&dir).await;
    let id = super::engine_steps::new_crewmate(&client, "claude").await;
    client
        .call(
            "crewmate_secret_set",
            json!({"id": id, "key": "API_TOKEN", "value": secret}),
        )
        .await
        .unwrap();
    let transcripts = dir.join("crew").join(&id).join("transcripts");

    // Off by default: a task leaves no recording.
    run_tasks(&client, &id, 1).await;
    assert!(
        !transcripts.exists(),
        "a recording was kept without being asked for"
    );
    let none = client
        .call("crew_replays", json!({"crewmate": id}))
        .await
        .unwrap();
    assert_eq!(
        none,
        json!({"recording": {"enabled": false, "keep": 20}, "replays": []})
    );

    // On, keeping two: three tasks leave the newest two.
    client
        .call(
            "crewmate_recording_set",
            json!({"id": id, "enabled": true, "keep": 2}),
        )
        .await
        .unwrap();
    let tasks = run_tasks(&client, &id, 3).await;
    let listed = client
        .call("crew_replays", json!({"crewmate": id}))
        .await
        .unwrap();
    let refs: Vec<&str> = listed["replays"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs.len(), 2, "{listed}");
    assert!(
        !refs.contains(&format!("task:{}:1", tasks[0]).as_str()),
        "the oldest stayed: {refs:?}"
    );
    let newest = format!("task:{}:1", tasks[2]);
    assert!(refs.contains(&newest.as_str()), "{refs:?}");

    // What is kept has no secret value, is private, and says what it is.
    let text =
        std::fs::read_to_string(transcripts.join(format!("{}-1.replay.jsonl", tasks[2]))).unwrap();
    assert!(!text.contains(secret), "the secret is in the recording");
    assert!(text.contains("[secret:API_TOKEN]"), "{text}");
    let header: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(
        (
            header["atlas_replay"].clone(),
            header["body"].clone(),
            header["origin"].clone()
        ),
        (json!(1), json!("claude-stream"), json!("recorded"))
    );
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(transcripts.join(format!("{}-1.replay.jsonl", tasks[2])))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // It plays back: a dry run of the recording decides the calls it holds, under a rule the owner is trying.
    let report = client
        .call(
            "crew_dry_run",
            json!({"crewmate": id, "replay_ref": newest, "policy": [deny_push()]}),
        )
        .await
        .unwrap();
    let steps = report["steps"].as_array().unwrap();
    let push = steps
        .iter()
        .find(|s| s["input"] == "git push origin HEAD")
        .unwrap();
    assert_eq!(
        (
            push["decision"]["decision"].as_str(),
            push["changed"].as_bool()
        ),
        (Some("deny"), Some(true))
    );
    assert_eq!(report["replay"]["origin"], "recorded");
    assert!(
        !report.to_string().contains(secret),
        "a report carries what a tool printed"
    );
    let audit = client
        .call("crewmate_audit", json!({"id": id, "kind": "dry_run"}))
        .await
        .unwrap();
    assert_eq!(audit["entries"].as_array().unwrap().len(), 1, "{audit}");

    contract_fixture(&report, &listed);

    // Deleted with the crewmate.
    client
        .call("crewmate_delete", json!({"id": id}))
        .await
        .unwrap();
    assert!(
        !transcripts.exists(),
        "the recordings outlived the crewmate"
    );
    client.call("shutdown", json!({})).await.ok();
}

fn tool(name: &str, input: Value, output: &str) -> Value {
    json!({"tool": name, "input": input, "output": output})
}

/// What the desktop and the phone read: the real serializer's `crew_dry_run` and `crew_replays` replies, with what changes
/// from run to run (ids, times, sizes) fixed.
fn contract_fixture(report: &Value, replays: &Value) {
    let mut report = report.clone();
    report["id"] = json!("dr_fixture");
    report["crewmate"] = json!("c_fixture");
    for s in report["steps"].as_array_mut().unwrap() {
        if s.get("task").is_some() {
            s["task"] = json!("t_fixture");
        }
        if s.get("action_hash").is_some() {
            s["action_hash"] = json!("hash_fixture");
        }
    }
    report["replay"]["ref"] = json!("task:t_fixture:1");
    let mut replays = replays.clone();
    for (i, r) in replays["replays"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        *r = json!({"ref": format!("task:t_fixture{i}:1"), "file": format!("t_fixture{i}-1.replay.jsonl"), "bytes": 1000, "modified": 1_800_000_000});
    }
    let fixture = json!({"report": report, "replays": replays});
    super::contract::check("crew_dry_run.json", &fixture);
}

#[test]
fn the_new_commands_have_their_phone_scopes_and_a_crewmate_connection_is_refused() {
    use crate::mobile::{Scope, required_scope};
    let cmd = |name: &str, args: Value| {
        serde_json::from_value::<crate::protocol::HostCmd>(json!({"cmd": name, "args": args}))
            .unwrap()
    };
    assert_eq!(
        required_scope(&cmd(
            "crew_dry_run",
            json!({"crewmate": "c", "replay": "x"})
        )),
        Ok(Scope::Read)
    );
    assert_eq!(
        required_scope(&cmd("crew_replays", json!({"crewmate": "c"}))),
        Ok(Scope::Read)
    );
    assert!(
        required_scope(&cmd(
            "crewmate_recording_set",
            json!({"id": "c", "enabled": true})
        ))
        .is_err(),
        "recording is not set from a phone"
    );
}
