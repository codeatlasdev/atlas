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
    _lock: std::sync::MutexGuard<'static, ()>,
    _tmp: tempfile::TempDir,
}

static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Tripwire {
    fn set() -> Self {
        let lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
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
            // SAFETY: serialised by `ENV`, and nextest gives every test its own process.
            unsafe { std::env::set_var(k, v) };
        }
        Self {
            shims,
            listener,
            old,
            _lock: lock,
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

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_change_is_dry_run_on_a_recorded_task_and_nothing_outside_the_scratch_dir_changes()
{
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

// The decision the report gives for a call is the one `approval::decide` makes for the same call on a real pane: the
// two are asked, not compared with constants.
#[tokio::test(flavor = "multi_thread")]
async fn every_call_of_a_replay_is_decided_as_the_real_approval_path_decides_it() {
    let rig = rig("claude", "bypass").await;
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
        ("Bash", json!({"command": "ls"})),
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
