//! What `runner.mjs` and `browser.mjs` promise, through the real runner: the spec on stdin, the report on stdout. Most
//! runs use the pinned browser (`bun scripts/browser.ts`); the sandbox ones use a stand-in that only says why it will not
//! start. A page reports what happened to it with an attribute a `wait_for` step looks for.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::tests::{browser_dir, have_node, skip};
use super::*;

/// A runtime in a temp dir: the runner's files and a `browser/` folder.
struct Runtime {
    tmp: tempfile::TempDir,
}

impl Runtime {
    fn empty() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        for (name, text) in [
            ("runner.mjs", RUNNER_MJS),
            ("browser.mjs", BROWSER_MJS),
            ("detectors.mjs", DETECTORS_MJS),
        ] {
            std::fs::write(tmp.path().join(name), text).unwrap();
        }
        Self { tmp }
    }

    /// With the pinned browser, or `None` after saying why (a failure where browsers are required).
    fn real(test: &str) -> Option<Self> {
        match browser_dir() {
            Ok(browser) => {
                let r = Self::empty();
                std::os::unix::fs::symlink(browser, r.path("browser")).unwrap();
                Some(r)
            }
            Err(why) => {
                skip(test, why);
                None
            }
        }
    }

    /// With `script` (a `/bin/sh` body) in place of the browser.
    fn stand_in(script: &str) -> Self {
        let r = Self::empty();
        std::fs::create_dir(r.path("browser")).unwrap();
        let p = r.path("browser/chrome-headless-shell");
        std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        r
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.tmp.path().join(rel)
    }

    /// The spec of one 390 px light cell of `url`, with `more` over it.
    fn spec(&self, url: &str, more: Value) -> Value {
        let mut spec = json!({
            "url": url, "widths": [390], "themes": ["light"], "engines": ["chromium"],
            "slow_network": false, "full_page": false, "steps": [], "out_dir": self.path("out"),
        });
        for (k, v) in more.as_object().unwrap() {
            spec[k] = v.clone();
        }
        spec
    }

    fn start(&self, spec: &Value) -> std::process::Child {
        let mut child = std::process::Command::new("node")
            .arg(self.path("runner.mjs"))
            .current_dir(self.tmp.path())
            .env("HOME", self.tmp.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(spec.to_string().as_bytes())
            .unwrap();
        child
    }

    fn report(&self, url: &str, more: Value) -> Value {
        finish(self.start(&self.spec(url, more)))
    }

    /// The first cell's error, `None` when it was captured.
    fn error(&self, url: &str, more: Value) -> Option<String> {
        let report = self.report(url, more);
        report["shots"][0]["error"].as_str().map(str::to_string)
    }
}

/// The runner's report; a runner that hangs fails the test rather than the suite.
fn finish(mut child: std::process::Child) -> Value {
    let out = child.stdout.take().unwrap();
    let pid = child.id();
    let (done, hung) = std::sync::mpsc::channel::<()>();
    let watchdog = std::thread::spawn(move || {
        if hung.recv_timeout(Duration::from_secs(60))
            == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            atlas_core::sys::terminate(pid);
        }
    });
    let said: Vec<String> = BufReader::new(out).lines().map(Result::unwrap).collect();
    let status = child.wait().unwrap();
    drop(done);
    watchdog.join().unwrap();
    assert!(
        status.success(),
        "the runner failed or hung: {status} {said:?}"
    );
    serde_json::from_str(said.iter().rev().find(|l| l.starts_with('{')).unwrap()).unwrap()
}

/// Serve on 127.0.0.1: `(path, content type, body)`; a path with no entry is never answered. Returns the port and the
/// request lines seen (as a proxy, the whole URL is in the line).
fn serve(routes: &[(&str, &str, &str)]) -> (u16, Arc<Mutex<Vec<String>>>) {
    let routes: Vec<(String, String, String)> = routes
        .iter()
        .map(|(p, t, b)| (p.to_string(), t.to_string(), b.to_string()))
        .collect();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let (routes, log) = (routes.clone(), log.clone());
            std::thread::spawn(move || answer(s, &routes, &log));
        }
    });
    (port, seen)
}

fn answer(mut s: TcpStream, routes: &[(String, String, String)], log: &Mutex<Vec<String>>) {
    let mut lines = BufReader::new(s.try_clone().unwrap()).lines();
    let Some(Ok(request)) = lines.next() else {
        return;
    };
    while lines.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
    log.lock().unwrap().push(request.clone());
    let path = request.split(' ').nth(1).unwrap_or("/");
    let Some((_, kind, body)) = routes.iter().find(|r| r.0 == path) else {
        std::thread::sleep(Duration::from_secs(60));
        return;
    };
    let attachment = if kind == "application/octet-stream" {
        "Content-Disposition: attachment; filename=atlas-download.bin\r\n"
    } else {
        ""
    };
    let _ = write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}; charset=utf-8\r\n{attachment}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// One page at `/`, and its URL.
fn page(html: &str) -> String {
    let (port, _) = serve(&[
        ("/", "text/html", html),
        ("/favicon.ico", "image/x-icon", ""),
    ]);
    format!("http://127.0.0.1:{port}/")
}

#[test]
fn steps_type_click_and_press_keys_as_a_person_does() {
    let Some(r) = Runtime::real("steps_type_click_and_press_keys_as_a_person_does") else {
        return;
    };
    let url = page(
        "<input id=who value=old><button id=go disabled>Go</button><div contenteditable id=note>old</div>\
         <script>setTimeout(() => go.disabled = false, 200);\
         go.onclick = (e) => { if (e.isTrusted) document.body.dataset.typed = who.value + ':' + note.textContent };\
         onkeydown = (e) => { document.body.dataset.key = [e.ctrlKey, e.shiftKey, e.key, e.code].join() }</script>",
    );
    let steps = json!([
        {"do": "fill", "selector": "#who", "text": "atlas"},
        {"do": "fill", "selector": "#note", "text": "hi"},
        {"do": "click", "selector": "#go"},
        {"do": "wait_for", "selector": "body[data-typed='atlas:hi']"},
        {"do": "press", "key": "Control+Shift+k"}, // i18n-ignore: a key chord a capture step sends, not text a person reads
        {"do": "wait_for", "selector": "body[data-key='true,true,K,KeyK']"},
        {"do": "press", "key": "ArrowDown"},
        {"do": "wait_for", "selector": "body[data-key='false,false,ArrowDown,ArrowDown']"},
    ]);
    assert_eq!(r.error(&url, json!({ "steps": steps })), None);
    let unknown = r.error(&url, json!({"steps": [{"do": "press", "key": "Entr"}]}));
    assert!(
        unknown
            .as_deref()
            .is_some_and(|e| e.contains("unknown key \"Entr\"")),
        "{unknown:?}"
    );
}

// A click that landed on whatever is over the button (a modal, a toast) would screenshot a page the person never sees.
#[test]
fn a_click_waits_for_the_element_to_be_visible_and_on_top() {
    let Some(r) = Runtime::real("a_click_waits_for_the_element_to_be_visible_and_on_top") else {
        return;
    };
    let html = |after: &str| {
        page(&format!(
            "<button id=go onclick=\"document.body.dataset.done=1\">Go</button><button id=hidden style=visibility:hidden>x</button>\
             <div id=over style=\"position:fixed;inset:0\"></div><script>{after}</script>"
        ))
    };
    let steps = json!([{"do": "click", "selector": "#go"}, {"do": "wait_for", "selector": "body[data-done]"}]);
    let quick = json!({"step": 800, "navigation": 10000});
    let covered = r.error(&html(""), json!({"steps": steps, "timeouts": quick}));
    assert!(
        covered
            .as_deref()
            .is_some_and(|e| e.contains("covered by <div>")),
        "{covered:?}"
    );
    assert_eq!(
        r.error(
            &html("setTimeout(() => over.remove(), 300)"),
            json!({ "steps": steps })
        ),
        None
    );
    let hidden = r.error(
        &html(""),
        json!({"steps": [{"do": "click", "selector": "#hidden"}], "timeouts": quick}),
    );
    assert!(
        hidden.as_deref().is_some_and(|e| e.contains("not visible")),
        "{hidden:?}"
    );
}

#[test]
fn a_selector_that_is_not_css_is_named_as_such() {
    let Some(r) = Runtime::real("a_selector_that_is_not_css_is_named_as_such") else {
        return;
    };
    let url = page("<button>Save</button>");
    for selector in [
        "text=Save",
        "button:has-text('Save')",
        "div >> button",
        "//button",
    ] {
        let e = r.error(
            &url,
            json!({"steps": [{"do": "click", "selector": selector}]}),
        );
        assert!(
            e.as_deref()
                .is_some_and(|e| e.contains("is not a CSS selector")),
            "{selector}: {e:?}"
        );
    }
}

// An unanswered dialog blocks the page: `load` never fires and no script runs.
#[test]
fn dialogs_are_dismissed() {
    let Some(r) = Runtime::real("dialogs_are_dismissed") else {
        return;
    };
    let url = page(
        "<body><script>alert('hi'); document.body.dataset.answer = String(confirm('sure?')) + prompt('name')</script>",
    );
    let steps = json!([{"do": "wait_for", "selector": "body[data-answer='falsenull']"}]);
    assert_eq!(
        r.error(
            &url,
            json!({"steps": steps, "timeouts": {"navigation": 10000, "step": 5000}})
        ),
        None
    );
}

#[test]
fn a_download_is_refused() {
    let Some(r) = Runtime::real("a_download_is_refused") else {
        return;
    };
    let (port, seen) = serve(&[
        ("/", "text/html", "<a id=get href=/file>get</a>"),
        ("/file", "application/octet-stream", "payload"),
    ]);
    let steps = json!([{"do": "click", "selector": "#get"}, {"do": "wait_ms", "ms": 800}]);
    let url = format!("http://127.0.0.1:{port}/");
    assert_eq!(r.error(&url, json!({ "steps": steps })), None);
    assert!(
        seen.lock().unwrap().iter().any(|l| l.contains("/file")),
        "the link was not followed"
    );
    fn find(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink()))
            .flat_map(|e| {
                if e.path().is_dir() {
                    find(&e.path())
                } else {
                    vec![e.path()]
                }
            })
            .filter(|p| p.to_string_lossy().contains("atlas-download"))
            .collect()
    }
    assert_eq!(
        find(r.tmp.path()),
        Vec::<PathBuf>::new(),
        "the file was saved"
    );
}

#[test]
fn slow_network_delays_every_request() {
    let Some(r) = Runtime::real("slow_network_delays_every_request") else {
        return;
    };
    let url = page(
        "<body><script>if (performance.getEntriesByType('navigation')[0].responseStart >= 400) document.body.dataset.slow = 1</script>",
    );
    let steps = json!([{"do": "wait_for", "selector": "body[data-slow]"}]);
    assert_eq!(
        r.error(&url, json!({"steps": steps, "slow_network": true})),
        None
    );
}

// Nothing a page does keeps the runner: each of these is a cell that failed, not a capture hostd kills after 300 s.
#[test]
fn a_page_that_never_finishes_ends_as_a_failed_cell() {
    let Some(r) = Runtime::real("a_page_that_never_finishes_ends_as_a_failed_cell") else {
        return;
    };
    let quick = json!({"navigation": 3000, "step": 500});
    let never_loads = page("<img src=/never>");
    let e = r.error(&never_loads, json!({ "timeouts": quick }));
    assert!(
        e.as_deref()
            .is_some_and(|e| e.contains("loading") && e.contains("3000 ms")),
        "{e:?}"
    );

    let url = page("<p>nothing to find</p>");
    let e = r.error(
        &url,
        json!({"steps": [{"do": "wait_for", "selector": "#later"}], "timeouts": quick}),
    );
    assert!(
        e.as_deref()
            .is_some_and(|e| e.contains("#later") && e.contains("500 ms")),
        "{e:?}"
    );

    // The page's thread never yields again: whatever asks it anything must give up.
    let spins = page("<script>onload = () => setTimeout(() => { for (;;); }, 0)</script>");
    let e = r.error(
        &spins,
        json!({"steps": [{"do": "wait_ms", "ms": 100}], "dom": true, "timeouts": quick}),
    );
    assert!(
        e.as_deref().is_some_and(|e| e.contains("took more than")),
        "{e:?}"
    );
}

/// The direct children of `pid`.
fn children(pid: u32) -> Vec<u32> {
    let out = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace().map(str::parse::<u32>);
            let (child, parent) = (f.next()?.ok()?, f.next()?.ok()?);
            (parent == pid).then_some(child)
        })
        .collect()
}

fn until(what: &str, done: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !done() {
        assert!(t0.elapsed() < atlas_core::scaling::HANG, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// The browser dying ends the run at once with a reason; the runner dying (hostd kills it on a cancel or its own
// timeout) takes the browser with it, because the browser's pipe closes.
#[test]
fn the_browser_and_the_runner_do_not_outlive_each_other() {
    let Some(r) = Runtime::real("the_browser_and_the_runner_do_not_outlive_each_other") else {
        return;
    };
    let (port, seen) = serve(&[]);
    let url = format!("http://127.0.0.1:{port}/held");
    let asked = |n: usize| {
        let seen = seen.clone();
        move || seen.lock().unwrap().len() >= n
    };

    let runner = r.start(&r.spec(&url, json!({})));
    until("the page was never asked for", asked(1));
    let browser = children(runner.id());
    assert_eq!(browser.len(), 1, "{browser:?}");
    kill_now(browser[0]);
    let report = finish(runner);
    let e = report["shots"][0]["error"].as_str().unwrap();
    assert!(e.contains("the browser stopped"), "{e}");

    let mut runner = r.start(&r.spec(&url, json!({})));
    until("the page was never asked for", asked(2));
    let browser = children(runner.id())[0];
    runner.kill().unwrap();
    runner.wait().unwrap();
    until("the browser outlived its runner", || {
        !atlas_core::sys::pid_alive(browser)
    });
}

/// SIGKILL, as a crash or the kernel's OOM killer would: a browser asked politely first fails what is loading.
fn kill_now(pid: u32) {
    let pid = pid.to_string();
    std::process::Command::new("kill")
        .args(["-9", &pid])
        .status()
        .unwrap();
}

/// The renderer processes of the browser that `runner` started.
fn renderers(runner: u32) -> Vec<u32> {
    let browser = children(runner);
    let out = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,args="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("--type=renderer"))
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (pid, parent) = (f.next()?.parse().ok()?, f.next()?.parse::<u32>().ok()?);
            browser.contains(&parent).then_some(pid)
        })
        .collect()
}

// A page that takes its renderer down (out of memory, an engine bug) fails its own cell; the browser serves the next one.
#[test]
fn a_renderer_that_crashes_fails_its_cell_and_the_next_one_still_runs() {
    let Some(r) =
        Runtime::real("a_renderer_that_crashes_fails_its_cell_and_the_next_one_still_runs")
    else {
        return;
    };
    let (port, seen) = serve(&[("/", "text/html", "<img src=/held>")]);
    let url = format!("http://127.0.0.1:{port}/");
    let runner = r.start(&r.spec(&url, json!({"themes": ["light", "dark"]})));
    for cell in 1..=2 {
        let seen = seen.clone();
        until("the page was never asked for", move || {
            seen.lock()
                .unwrap()
                .iter()
                .filter(|l| l.contains("/held"))
                .count()
                >= cell
        });
        let pids = renderers(runner.id());
        assert!(!pids.is_empty(), "no renderer to crash");
        pids.into_iter().for_each(kill_now);
    }
    let report = finish(runner);
    assert_eq!(report["shots"].as_array().unwrap().len(), 2);
    for shot in report["shots"].as_array().unwrap() {
        let e = shot["error"].as_str().unwrap_or_default();
        assert!(e.contains("crashed"), "{report}");
    }
}

/// What Chromium prints where a user may not start its sandbox.
const NO_SANDBOX: &str =
    "[1:1:FATAL:zygote_host_impl_linux.cc(128)] No usable sandbox! Update your kernel";

/// A browser that logs its flags and dies: with `first` while the sandbox is on, else with something else.
fn refuses(first: &str) -> (Runtime, PathBuf) {
    let r = Runtime::stand_in("");
    let log = r.path("launches");
    let p = r.path("browser/chrome-headless-shell");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\ncase \"$*\" in *--no-sandbox*) echo off >> '{log}'; echo 'stub: no browser here' >&2;; \
             *) echo on >> '{log}'; echo '{first}' >&2;; esac\nexit 1\n",
            log = log.display()
        ),
    )
    .unwrap();
    (r, log)
}

// The sandbox is on unless this user cannot start one: only Chromium's own message about that is retried without it,
// and not at all when the policy requires the sandbox.
#[test]
fn the_sandbox_is_on_and_only_its_own_refusal_is_retried_without_it() {
    if !have_node() {
        return skip(
            "the_sandbox_is_on_and_only_its_own_refusal_is_retried_without_it",
            "no node",
        );
    }
    let launches = |log: &Path| {
        std::fs::read_to_string(log)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };

    let (r, log) = refuses(NO_SANDBOX);
    let report = r.report("http://127.0.0.1:1/", json!({}));
    assert_eq!(launches(&log), "on off");
    assert_eq!(report["sandbox"], json!({"chromium": false}));
    assert!(
        report["sandbox_reason"]["chromium"]
            .as_str()
            .unwrap()
            .contains("No usable sandbox"),
        "{report}"
    );
    assert!(
        report["shots"][0]["error"]
            .as_str()
            .unwrap()
            .contains("no browser here"),
        "{report}"
    );

    let (r, log) = refuses(NO_SANDBOX);
    let report = r.report("http://127.0.0.1:1/", json!({"sandbox_required": true}));
    assert_eq!(
        launches(&log),
        "on",
        "required: no launch without the sandbox"
    );
    assert_eq!(report["sandbox"], json!({"chromium": false}));
    assert!(
        report["shots"][0]["error"]
            .as_str()
            .unwrap()
            .contains("No usable sandbox"),
        "{report}"
    );

    let (r, log) = refuses("error while loading shared libraries: libnss3.so");
    let report = r.report("http://127.0.0.1:1/", json!({}));
    assert_eq!(
        launches(&log),
        "on",
        "another failure is not a reason to drop the sandbox"
    );
    assert_eq!(report["sandbox"], json!({}));
    assert!(
        report["shots"][0]["error"]
            .as_str()
            .unwrap()
            .contains("libnss3"),
        "{report}"
    );
}

// A browser that reaches loopback without the proxy (Chromium's default) cannot be judged by it: the engine is not used.
#[test]
fn a_browser_that_bypasses_the_proxy_for_loopback_is_not_used() {
    let Ok(browser) = browser_dir() else {
        return skip(
            "a_browser_that_bypasses_the_proxy_for_loopback_is_not_used",
            "no browser",
        );
    };
    // The real browser, started without the flag that makes it proxy loopback.
    let r = Runtime::stand_in(&format!(
        "n=$#; while [ $n -gt 0 ]; do a=$1; shift; case $a in --proxy-bypass-list=*) ;; *) set -- \"$@\" \"$a\";; esac; n=$((n-1)); done\n\
         exec '{}/chrome-headless-shell' \"$@\"",
        browser.display()
    ));
    let (proxy, _) = serve(&[]);
    let (target, hits) = serve(&[("/", "text/html", "<p>x")]);
    let e = r.error(
        &format!("http://127.0.0.1:{target}/"),
        json!({"proxy": format!("http://127.0.0.1:{proxy}")}),
    );
    assert!(
        e.as_deref().is_some_and(
            |e| e.contains("does not send loopback addresses through the network guard")
        ),
        "{e:?}"
    );
    assert!(
        hits.lock().unwrap().is_empty(),
        "the page was loaded anyway"
    );
}

// In its own network namespace the crewmate's loopback is its own, reached directly; everything else still goes through
// the proxy.
#[test]
fn in_a_network_namespace_loopback_is_direct_and_the_rest_goes_through_the_proxy() {
    let Some(r) = Runtime::real(
        "in_a_network_namespace_loopback_is_direct_and_the_rest_goes_through_the_proxy",
    ) else {
        return;
    };
    let (proxy, proxied) = serve(&[("http://outside.invalid/x", "text/plain", "x")]);
    let url = page("<img src=http://outside.invalid/x>");
    let e = r.error(
        &url,
        json!({"proxy": format!("http://127.0.0.1:{proxy}"), "netns": true}),
    );
    assert_eq!(e, None, "the page on loopback did not load");
    let proxied = proxied.lock().unwrap();
    assert!(
        proxied.iter().any(|l| l.contains("outside.invalid")),
        "{proxied:?}"
    );
    assert!(
        !proxied.iter().any(|l| l.contains("127.0.0.1")),
        "{proxied:?}"
    );
}
