//! The capture runner as the crewmate (#693), through a real spawn helper (`spawn::testing`): hostd's client, the helper's
//! validation and spawn, the pipe, the limit, the proxy and the copy out of the crewmate's tree are the real code; the
//! runner is a shell script standing in for `node runner.mjs` (installed as the capture runtime's own `node/bin/node`, which the
//! helper starts only for the runner of the capture runtime), and the crewmate's user is the current one. That the process runs as a *different*
//! uid is the root tests' and the real-systemd end-to-end test's (`scripts/crew-e2e.sh`, "capture runs as the crewmate").

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::crew::spawn::layout;
use crate::crew::spawn::testing::{Rig, USER, rig};

/// A rig whose capture runtime has a runner (the file the helper checks for), a `node` that runs `script`, and the reach
/// of a crewmate that runs its runner as itself.
fn world(script: &str) -> (Rig, Reach) {
    let r = rig();
    std::fs::create_dir_all(r.capture_dir()).unwrap();
    std::fs::write(r.capture_dir().join("runner.mjs"), "// the runner\n").unwrap();
    r.capture_node(&fake_node(script));
    // As a server with isolation: hostd holds the proxy's ports and leases them. The test's own: any of `GUARD_PORTS` may
    // be held by another worktree's captures (#1420).
    super::guard::TEST_POOL.set(Some(super::guard::tests::pool_of_free_ports(8).0));
    let uid = atlas_core::sys::euid();
    let reach = Reach {
        uid,
        crewmate: "c".into(),
        egress: std::sync::Arc::new(spec::open_egress()),
        live: None,
        sandbox_required: false,
        audit: None,
        net: None,
        runner: Some(AsCrewmate {
            client: r.client.clone(),
            user: USER.into(),
            work: r.work(),
            home: r.cm.join("home"),
            runtime: r.capture_dir(),
        }),
    };
    (r, reach)
}

/// What `node` is in the rig: reads the spec on stdin to its end, finds the folder it was given, runs `body`.
fn fake_node(body: &str) -> String {
    // The helper pins the process's PATH to the engine folders: the script names the tools it uses.
    format!(
        "PATH=/usr/bin:/bin:$PATH\nSPEC=$(cat)\nOUT=$(printf '%s' \"$SPEC\" | sed -n 's/.*\"out_dir\":\"\\([^\"]*\\)\".*/\\1/p')\nmkdir -p \"$OUT\"\n{body}"
    )
}

/// The one cell the specs below ask for.
const CELL: &str = "chromium-390px-light";

fn spec_for(port: u16, reach: &Reach) -> Spec {
    let mut s = Spec::from_args(&json!({
        "url": format!("http://127.0.0.1:{port}/"), "engines": ["chromium"],
        "widths": [390], "themes": ["light"], "full_page": false, "dom": true,
    }))
    .unwrap();
    s.reach = Some(reach.clone());
    s
}

/// The listener table that makes `port` the crewmate's own server (the guard's `/proc/net/tcp` on Linux).
fn own_server(port: u16, reach: &Reach) {
    *guard::TEST_TABLES.lock() = Some(guard::tests::tcp(&[("127.0.0.1", port, reach.uid)]));
}

/// A runner that writes its picture, its spec and a probe of itself, and prints noise (a browser's warning, on stderr, merged
/// into stdout by the helper) before the report.
const WRITES_A_PAGE: &str = r#"
printf '\211PNG\r\n\032\nshot' > "$OUT/chromium-390px-light.png"
printf '%s' "$SPEC" > "$OUT/chromium-390px-light.dom.json"
printf 'uid=%s\npwd=%s\nbrowsers=%s\n' "$(id -u)" "$(pwd)" "$PLAYWRIGHT_BROWSERS_PATH" > "$OUT/chromium-390px-light.findings.json"
echo 'browser warning: nothing to worry about' >&2
printf '{"shots":[{"engine":"chromium","width":390,"theme":"light","path":"%s/chromium-390px-light.png","dom":"%s/chromium-390px-light.dom.json","findings":"%s/chromium-390px-light.findings.json"}],"sandbox":{"chromium":true}}\n' "$OUT" "$OUT" "$OUT"
"#;

fn json_of(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

// Before: `node runner.mjs` ran as the crew user, outside every crewmate's chain and cgroup, with Chromium's sandbox off.
// Now it is the helper that starts it, as the crewmate, from the capture runtime, with the proxy the crewmate's chain
// lets it reach and the sandbox asked for; what it wrote is copied out of the crewmate's tree and the tree is left clean.
#[tokio::test(flavor = "multi_thread")]
async fn the_runner_runs_through_the_helper_as_the_crewmate_and_what_it_wrote_is_copied_out() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    let (r, reach) = world(WRITES_A_PAGE);
    // As a server with isolation: hostd holds the proxy's ports and leases one. The test's own, not `GUARD_PORTS`.
    let (pool, ports) = super::guard::tests::pool_of_free_ports(2);
    super::guard::TEST_POOL.set(Some(pool));
    let tmp = tempfile::tempdir().unwrap();
    let (out, port) = (tmp.path().join("out"), 5173);
    std::fs::create_dir_all(&out).unwrap();
    own_server(port, &reach);

    let got = run(tmp.path(), &spec_for(port, &reach), &out)
        .await
        .unwrap();

    // The files are hostd's copies, in hostd's folder; the pictures are the runner's.
    let (_, png) = &got.files[0];
    assert_eq!(png, &out.join(format!("{CELL}.png")));
    assert_eq!(std::fs::read(png).unwrap(), b"\x89PNG\r\n\x1a\nshot");
    assert!(!png.starts_with(r.work()), "{}", png.display());
    // Chromium's own sandbox: the runner says it was on, and hostd hands that on.
    assert!(got.sandbox["chromium"]);

    // What the runner was told: its folder in the crewmate's tree, the proxy on a port every chain lets through, the
    // sandbox, and that the chain does the rest.
    let told = json_of(&got.doms[0].1);
    let theirs = PathBuf::from(told["out_dir"].as_str().unwrap());
    assert!(
        theirs.starts_with(r.work().join(".atlas/capture")),
        "{}",
        theirs.display()
    );
    let proxy = told["proxy"].as_str().unwrap();
    let port_of_proxy: u16 = proxy.rsplit(':').next().unwrap().parse().unwrap();
    assert!(ports.contains(&port_of_proxy), "{proxy}");
    assert_eq!(
        (told["sandbox"].clone(), told["firewalled"].clone()),
        (json!(true), json!(true))
    );

    // Where it ran: the crewmate's home, with no variable of its own.
    let probe = std::fs::read_to_string(&got.findings[0].1).unwrap();
    assert!(probe.contains(&format!("uid={}", reach.uid)), "{probe}");
    let home = std::fs::canonicalize(r.cm.join("home")).unwrap();
    assert!(
        probe.contains(&format!("pwd={}", home.display())),
        "{probe}"
    );
    assert!(probe.contains("browsers=\n"), "{probe}");
    // The crewmate's tree is left as it was: the run's folder is gone.
    assert!(!theirs.exists(), "{} still exists", theirs.display());
    *guard::TEST_TABLES.lock() = None;
}

// What the runner names in its report is the crewmate's own program's word. A file outside the folder it was given, a name
// that climbs out of it and a picture that is a link to something hostd can read are all refused, and hostd copies nothing
// of what they point at.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_that_names_a_file_outside_the_runners_folder_or_a_link_is_refused() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    for (what, body, why) in [
        (
            "a path outside its folder",
            r#"printf '{"shots":[{"engine":"chromium","width":390,"theme":"light","path":"/etc/hostname","dom":"/etc/hostname"}]}'"#,
            "not a file of its own output folder",
        ),
        (
            "a name that climbs out of it",
            r#"printf '{"shots":[{"engine":"chromium","width":390,"theme":"light","path":"%s/../x.png","dom":"%s/../x.png"}]}' "$OUT" "$OUT""#,
            "not a file of its own output folder",
        ),
        (
            "a link to a file hostd can read",
            r#"echo secret > "$OUT/../secret.txt"; ln -s ../secret.txt "$OUT/chromium-390px-light.png"; ln -s ../secret.txt "$OUT/chromium-390px-light.dom.json"
printf '{"shots":[{"engine":"chromium","width":390,"theme":"light","path":"%s/chromium-390px-light.png","dom":"%s/chromium-390px-light.dom.json"}]}' "$OUT" "$OUT""#,
            "cannot read",
        ),
    ] {
        let (r, reach) = world(body);
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        own_server(5173, &reach);
        let e = run(tmp.path(), &spec_for(5173, &reach), &out)
            .await
            .unwrap_err();
        assert!(e.contains(why), "{what}: {e}");
        assert_eq!(
            std::fs::read_dir(&out).unwrap().count(),
            0,
            "{what}: nothing was copied"
        );
        drop(r);
    }
    *guard::TEST_TABLES.lock() = None;
}

// A runner that fails says why, from the end of what it printed (stderr is merged into it); one that prints no report is an
// error that quotes what came out.
#[tokio::test(flavor = "multi_thread")]
async fn a_runner_that_fails_or_prints_no_report_is_an_error_with_what_it_printed() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    let (r, reach) = world("echo 'browserType.launch: Executable does not exist' >&2; exit 7");
    let tmp = tempfile::tempdir().unwrap();
    own_server(5173, &reach);
    let e = run(tmp.path(), &spec_for(5173, &reach), tmp.path())
        .await
        .unwrap_err();
    assert!(
        e.contains("exited with 7") && e.contains("Executable does not exist"),
        "{e}"
    );
    drop(r);

    let (r, reach) = world("echo 'nothing to see'");
    let e = run(tmp.path(), &spec_for(5173, &reach), tmp.path())
        .await
        .unwrap_err();
    assert!(
        e.contains("report is not valid") && e.contains("nothing to see"),
        "{e}"
    );
    drop(r);
    *guard::TEST_TABLES.lock() = None;
}

// A server whose runtime is not installed says so before anything starts, naming the file.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_the_runtime_says_where_it_looked() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    let (r, reach) = world("exit 0");
    std::fs::remove_file(r.capture_dir().join("runner.mjs")).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    own_server(5173, &reach);
    let e = run(tmp.path(), &spec_for(5173, &reach), tmp.path())
        .await
        .unwrap_err();
    assert!(
        e.contains("browsers are not installed") && e.contains("runner.mjs"),
        "{e}"
    );
    // A page out of the crewmate's reach is refused first, whether or not the runtime is there.
    let e = run(tmp.path(), &spec_for(5174, &reach), tmp.path())
        .await
        .unwrap_err();
    assert!(e.contains("no server of yours"), "{e}");
    *guard::TEST_TABLES.lock() = None;
}

// A runtime that has the runner and no Node of its own (installed before the pinned Node, or half done) is not run with
// whatever `node` the server has: it says where the Node should be and what to run. The rig's engine directory has a
// `node` that would succeed, which is exactly what must not be used.
#[tokio::test(flavor = "multi_thread")]
async fn a_runtime_without_its_own_node_is_not_run_with_the_servers_node() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    let (r, reach) = world("exit 0");
    r.engine("node", "echo this is the server's node >&2; exit 0");
    std::fs::remove_file(layout::capture_node(&r.capture_dir().to_string_lossy())).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    own_server(5173, &reach);
    let e = run(tmp.path(), &spec_for(5173, &reach), tmp.path())
        .await
        .unwrap_err();
    assert!(
        e.contains("browsers are not installed") && e.contains("node/bin/node"),
        "{e}"
    );
    *guard::TEST_TABLES.lock() = None;
}

// The runner that takes too long is stopped, and its process with it (the session's group is killed when the run ends).
#[tokio::test(flavor = "multi_thread")]
async fn a_runner_over_its_time_is_stopped_and_does_not_outlive_the_capture() {
    let _lock = TEST_LOCK.lock().await;
    let (r, reach) = world(r#"echo $$ > "$OUT/../pid"; sleep 60"#);
    let tmp = tempfile::tempdir().unwrap();
    own_server(5173, &reach);
    // On a busy machine the first limit can end before the script has written its pid: that run says nothing about a
    // runner that was working, so it is given longer.
    let mut pid = None;
    for limit in [700, 5_000, 20_000] {
        *TEST_RUNNER.lock() = Some((PathBuf::new(), Duration::from_millis(limit)));
        let e = run(tmp.path(), &spec_for(5173, &reach), tmp.path())
            .await
            .unwrap_err();
        assert!(e.contains("was stopped"), "{e}");
        pid = std::fs::read_to_string(r.work().join(".atlas/capture/pid"))
            .ok()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty());
        if pid.is_some() {
            break;
        }
    }
    *TEST_RUNNER.lock() = None;
    let pid = pid.expect("the runner started");
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", &pid])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    for _ in 0..50 {
        if !alive() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!alive(), "the runner (pid {pid}) is still running");
    *guard::TEST_TABLES.lock() = None;
}

// Two parallel captures of one crewmate respect the limit: no more than `PER_CREWMATE` runners at once, and the others
// wait for a place instead of failing.
#[tokio::test(flavor = "multi_thread")]
async fn captures_of_one_crewmate_run_at_most_the_limit_at_once_and_the_rest_wait() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    let base = tempfile::tempdir().unwrap();
    let (locks, peaks) = (base.path().join("locks"), base.path().join("peaks"));
    std::fs::create_dir_all(&locks).unwrap();
    // Each runner marks itself, counts the marks, and unmarks itself when done: the count is how many ran together.
    let body = format!(
        r#"mkdir "{locks}/$$"; ls "{locks}" | wc -l | tr -d ' ' >> "{peaks}"; sleep 0.5; rmdir "{locks}/$$"
{WRITES_A_PAGE}"#,
        locks = locks.display(),
        peaks = peaks.display(),
    );
    let (r, reach) = world(&body);
    let tmp = tempfile::tempdir().unwrap();
    own_server(5173, &reach);
    let outs: Vec<PathBuf> = (0..4)
        .map(|i| {
            let o = tmp.path().join(format!("out{i}"));
            std::fs::create_dir_all(&o).unwrap();
            o
        })
        .collect();
    let spec = spec_for(5173, &reach);
    let (a, b, c, d) = tokio::join!(
        run(tmp.path(), &spec, &outs[0]),
        run(tmp.path(), &spec, &outs[1]),
        run(tmp.path(), &spec, &outs[2]),
        run(tmp.path(), &spec, &outs[3]),
    );
    for each in [a, b, c, d] {
        assert!(each.is_ok(), "{:?}", each.err());
    }
    let peaks: Vec<usize> = std::fs::read_to_string(&peaks)
        .unwrap()
        .lines()
        .map(|l| l.trim().parse().unwrap())
        .collect();
    assert_eq!(peaks.len(), 4, "every capture ran: {peaks:?}");
    assert_eq!(
        peaks.iter().max().copied(),
        Some(limit::PER_CREWMATE),
        "as many as the limit ran together, never more: {peaks:?}"
    );
    drop(r);
    *guard::TEST_TABLES.lock() = None;
}

/// A runner that reports its Chromium started without its own sandbox, and why.
const NO_SANDBOX: &str = r#"
printf '\211PNG\r\n\032\nshot' > "$OUT/chromium-390px-light.png"
printf '%s' "$SPEC" > "$OUT/chromium-390px-light.dom.json"
printf '{"shots":[{"engine":"chromium","width":390,"theme":"light","path":"%s/chromium-390px-light.png","dom":"%s/chromium-390px-light.dom.json"}],"sandbox":{"chromium":false},"sandbox_reason":{"chromium":"No usable sandbox! apparmor_restrict_unprivileged_userns"}}\n' "$OUT" "$OUT"
"#;

// F3: a Chromium that fell back to `--no-sandbox` is in the audit with why, and the crew policy `capture_sandbox: required`
// turns the fallback into an error (the runner is told not to fall back, and a report that says it did is refused).
#[tokio::test(flavor = "multi_thread")]
async fn a_browser_without_its_sandbox_is_audited_and_refused_when_the_policy_requires_it() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    let base = tempfile::tempdir().unwrap();
    // The audit only records for a crewmate of the crew (its folder exists), never makes one.
    std::fs::create_dir_all(base.path().join("crew/c")).unwrap();
    let audit = std::sync::Arc::new(crate::crew::audit::Audit::new(base.path()));
    for required in [false, true] {
        let (_r, mut reach) = world(NO_SANDBOX);
        reach.sandbox_required = required;
        reach.audit = Some(audit.clone());
        let tmp = tempfile::tempdir().unwrap();
        own_server(5173, &reach);
        let got = run(tmp.path(), &spec_for(5173, &reach), tmp.path()).await;
        if required {
            let e = got.unwrap_err();
            assert!(
                e.contains("capture_sandbox: required")
                    && e.contains("apparmor_restrict_unprivileged_userns"),
                "{e}"
            );
        } else {
            assert!(
                !got.unwrap().sandbox["chromium"],
                "preferred: it runs, and says so"
            );
        }
    }
    let log = std::fs::read_to_string(base.path().join("crew/c/audit.jsonl")).unwrap();
    let lines: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let fell: Vec<_> = lines
        .iter()
        .filter(|l| l["kind"] == "capture_sandbox")
        .collect();
    assert_eq!(fell.len(), 2, "{lines:?}");
    assert_eq!(fell[0]["chromium_sandbox"], false);
    assert!(
        fell[0]["reason"]
            .as_str()
            .unwrap()
            .contains("No usable sandbox"),
        "{fell:?}"
    );
    assert_eq!(
        (fell[0]["required"].clone(), fell[1]["required"].clone()),
        (json!(false), json!(true))
    );
    assert_eq!(fell[0]["crewmate_id"], "c");
    assert_eq!(
        (fell[0]["refused"].clone(), fell[1]["refused"].clone()),
        (json!(false), json!(true)),
        "only a capture the policy refused is `refused`"
    );
    *guard::TEST_TABLES.lock() = None;
}

/// What the real runner prints under `capture_sandbox: required` when Chromium cannot have its sandbox: every cell failed with
/// the launch's own error, and the report still says the sandbox is off and why (the runner does not fall back).
const NO_SANDBOX_REQUIRED_FAILED: &str = r#"
printf '{"shots":[{"engine":"chromium","width":390,"theme":"light","error":"browserType.launch: Target page, context or browser has been closed."}],"sandbox":{"chromium":false},"sandbox_reason":{"chromium":"Chromium sandboxing failed!"}}\n'
"#;

// A runner that failed because the sandbox is required and missing is answered with the policy's message and its fix (not the
// browser's "has been closed"), and the audit says the capture was refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_capture_under_required_gets_the_policys_message_and_an_audit_line() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    let base = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(base.path().join("crew/c")).unwrap();
    let audit = std::sync::Arc::new(crate::crew::audit::Audit::new(base.path()));
    let (_r, mut reach) = world(NO_SANDBOX_REQUIRED_FAILED);
    reach.sandbox_required = true;
    reach.audit = Some(audit);
    let tmp = tempfile::tempdir().unwrap();
    own_server(5173, &reach);
    let e = run(tmp.path(), &spec_for(5173, &reach), tmp.path())
        .await
        .unwrap_err();
    assert!(
        e.contains("capture_sandbox: required")
            && e.contains("Chromium sandboxing failed!")
            && e.contains("kernel.apparmor_restrict_unprivileged_userns=0")
            && !e.contains("has been closed"),
        "{e}"
    );
    let log = std::fs::read_to_string(base.path().join("crew/c/audit.jsonl")).unwrap();
    let line: Value = log
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|l| l["kind"] == "capture_sandbox")
        .expect("a capture_sandbox audit line");
    assert_eq!(
        (
            line["chromium_sandbox"].clone(),
            line["required"].clone(),
            line["refused"].clone()
        ),
        (json!(false), json!(true), json!(true))
    );
    *guard::TEST_TABLES.lock() = None;
}

// F1 through the whole run: a page of a denied host is refused before any browser starts, whatever the proxy would do.
#[tokio::test(flavor = "multi_thread")]
async fn a_capture_of_a_host_the_crewmates_rules_deny_is_refused_before_the_runner_starts() {
    let _lock = TEST_LOCK.lock().await;
    *TEST_RUNNER.lock() = None;
    let (_r, mut reach) = world(WRITES_A_PAGE);
    reach.egress = std::sync::Arc::new(crate::crew::spawn::egress::Applied {
        ssh: false,
        hosts: [("prod".to_string(), vec!["203.0.113.7".to_string()])].into(),
        ports: vec![80, 443],
        unresolved: vec![],
    });
    let tmp = tempfile::tempdir().unwrap();
    for (url, why) in [
        (
            "http://203.0.113.7/",
            "denied by this crewmate's egress rules",
        ),
        ("http://203.0.113.50:22/", "ssh is denied"),
        ("http://203.0.113.50:8080/", "not open to this crewmate"),
    ] {
        let mut s = spec_for(5173, &reach);
        s.url = url.into();
        let e = run(tmp.path(), &s, tmp.path()).await.unwrap_err();
        assert!(e.contains(why), "{url}: {e}");
    }
}
