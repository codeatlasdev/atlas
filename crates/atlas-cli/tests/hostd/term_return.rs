//! #1569: terminals come back after a reboot, a power loss or the loss of the keeper. `kill -9` of the keeper,
//! hostd and every program stands for the reboot. Every test has its own `HOME` and hostd dir, ends what it
//! started by pid. Its own programs come first on `PATH`, so no real engine is ever run.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use atlas_host::{HostClient, paths};
use serde_json::{Value, json};

use crate::common::*;

const OMP_HOOK: &str = include_str!("../../src/commands/setup/atlas_status.ts");

fn kill9(pid: u32) {
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
}

struct Machine {
    tmp: tempfile::TempDir,
    pids: std::cell::RefCell<Vec<u32>>,
}

impl Machine {
    fn new() -> Self {
        // Short: a unix socket path has about 100 bytes.
        let tmp = tempfile::Builder::new()
            .prefix("ret")
            .tempdir_in("/tmp")
            .unwrap();
        let m = Self {
            tmp,
            pids: Default::default(),
        };
        // The guard every suite shares: home, shell configs, a fake of each engine, no network.
        fake_home(m.dir());
        m
    }

    fn dir(&self) -> &Path {
        self.tmp.path()
    }

    fn bin(&self, name: &str) -> PathBuf {
        self.dir().join("bin").join(name)
    }

    fn path_var(&self) -> String {
        format!(
            "{}:{}:/usr/bin:/bin",
            self.dir().join("bin").display(),
            Path::new(BIN).parent().unwrap().display()
        )
    }

    fn script(&self, name: &str, body: &str) -> PathBuf {
        let p = self.bin(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .envs(write_home(self.dir()))
            .env(paths::DIR_ENV, self.dir())
            .env("PATH", self.path_var())
            .env_remove("ATLAS_PTY_ID");
        c
    }

    async fn start(&self) -> (Daemon, HostClient) {
        let child = self
            .command(&["hostd", "--dir"])
            .arg(self.dir())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(paths::open_log(self.dir()).unwrap())
            .spawn()
            .unwrap();
        (Daemon(child), connect_when_up(self.dir()).await)
    }

    /// `kill -9` of hostd, then the keeper, then every program: what a power loss leaves.
    async fn power_off(&self, mut hostd: Daemon, c: HostClient) {
        for p in list(&c).await {
            if let Some(pid) = p["pid"].as_u64() {
                self.pids.borrow_mut().push(pid as u32);
            }
        }
        drop(c);
        kill9(hostd.0.id());
        let _ = hostd.0.wait();
        if let Some(k) = atlas_host::keeper::pid(self.dir()) {
            kill9(k);
        }
        let pids = self.pids.take();
        for p in pids {
            kill9(p);
            wait_until("a program to end", || !atlas_core::sys::pid_alive(p)).await;
        }
    }

    fn scroll(&self, pty: &str, ext: &str) -> PathBuf {
        paths::scrollback_dir(self.dir()).join(format!("{pty}.{ext}"))
    }

    fn record(&self, pty: &str) -> Value {
        std::fs::read(self.scroll(pty, "return"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn screen(&self, pty: &str) -> String {
        String::from_utf8_lossy(&std::fs::read(self.scroll(pty, "bin")).unwrap_or_default())
            .into_owned()
    }

    fn come_back(&self, args: &[&str]) -> Value {
        let o = self
            .command(&["term", "return", "--json"])
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {o:?}"))
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let dir = self.dir().to_path_buf();
        if std::thread::panicking() {
            let log = std::fs::read_to_string(paths::log(&dir)).unwrap_or_default();
            eprintln!("hostd.log:\n{log}");
        }
        let hostd = atlas_host::client::live_hostd_pid(&dir);
        if let Some(k) = atlas_host::keeper::pid(&dir) {
            kill9(k);
        }
        if let Some(h) = hostd {
            drop(Pid::of(h.into(), &dir));
        }
        for &p in self.pids.borrow().iter() {
            kill9(p);
        }
    }
}

async fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..300 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

async fn list(c: &HostClient) -> Vec<Value> {
    c.call("pty_list", json!({})).await.unwrap()["ptys"]
        .as_array()
        .cloned()
        .unwrap()
}

async fn entry(c: &HostClient, pty: &str) -> Value {
    let l = list(c).await;
    l.iter()
        .find(|p| p["pty"] == pty)
        .cloned()
        .unwrap_or_else(|| panic!("{pty} is gone: {l:?}"))
}

/// A terminal at a `/bin/sh` prompt in `cwd`: a shell that sets no title of its own.
async fn shell(m: &Machine, c: &HostClient, cwd: &Path) -> String {
    let req = json!({"cwd": cwd, "argv": ["/bin/sh"], "env": {"PATH": m.path_var()}});
    c.call("pty_create", req).await.unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn type_line(c: &HostClient, pty: &str, line: &str) {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.encode(format!("{line}\r"));
    c.call("pty_write", json!({"pty": pty, "data": data}))
        .await
        .unwrap();
}

async fn replay(m: &Machine, pty: &str) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let mut raw = atlas_host::client::attach_raw(m.dir(), pty, true)
        .await
        .unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), raw.reader.read_to_end(&mut got))
        .await
        .unwrap()
        .unwrap();
    got
}

fn lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn ten_terminals_come_back_after_a_power_loss_with_folder_title_size_and_screen() {
    let m = Machine::new();
    let (d, c) = m.start().await;
    let root = std::fs::canonicalize(m.dir()).unwrap();
    let mut ptys = Vec::new();
    for i in 0..10u16 {
        let sub = root.join(format!("work{i}"));
        std::fs::create_dir_all(&sub).unwrap();
        let pty = shell(&m, &c, &root).await;
        c.call(
            "pty_resize",
            json!({"pty": pty, "cols": 100 + i, "rows": 30 + i}),
        )
        .await
        .unwrap();
        let alt = if i == 0 { "\\033[?1049h" } else { "" };
        type_line(
            &c,
            &pty,
            &format!(
                "cd {}; printf '\\033]2;title-{i}\\007{alt}screen-%s\\n' {i}",
                sub.display()
            ),
        )
        .await;
        ptys.push((pty, sub));
    }
    for (i, (pty, sub)) in ptys.iter().enumerate() {
        let ready = || {
            let r = m.record(pty);
            r["cwd"] == sub.to_str().unwrap()
                && r["title"] == format!("title-{i}")
                && m.screen(pty).contains(&format!("screen-{i}"))
        };
        for _ in 0..300 {
            if ready() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            ready(),
            "terminal {i}: record {} screen {:?}",
            m.record(pty),
            m.screen(pty)
        );
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let screens: Vec<Vec<u8>> = ptys
        .iter()
        .map(|(p, _)| std::fs::read(m.scroll(p, "bin")).unwrap())
        .collect();
    m.power_off(d, c).await;

    let (_d, c) = m.start().await;
    for (i, (pty, sub)) in ptys.iter().enumerate() {
        let e = entry(&c, pty).await;
        assert_eq!(e["cwd"], sub.to_str().unwrap(), "{e}");
        assert_eq!(e["title"], format!("title-{i}"), "{e}");
        assert_eq!((&e["cols"], &e["rows"]), (&json!(100 + i), &json!(30 + i)));
        assert_eq!(e["returned"]["restored"], false, "{e}");
        assert_eq!(e["returned"]["command"]["kind"], "none", "{e}");
        assert_eq!(replay(&m, pty).await, screens[i], "screen of terminal {i}");
    }
    let done = m.come_back(&["--all"]);
    assert_eq!(done["terminals"].as_array().unwrap().len(), 10, "{done}");
    for (i, (pty, sub)) in ptys.iter().enumerate() {
        let e = entry(&c, pty).await;
        assert!(e["exited"].is_null(), "{e}");
        assert!(e["returned"].is_null(), "{e}");
        assert_eq!(e["argv"], json!(["/bin/sh"]), "the shell it had: {e}");
        wait_until("the new shell", || m.screen(pty).len() > screens[i].len()).await;
        let after = std::fs::read(m.scroll(pty, "bin")).unwrap();
        assert!(after.starts_with(&screens[i]), "the old screen stays");
        let added = String::from_utf8_lossy(&after[screens[i].len()..]).into_owned();
        assert!(
            added.contains("\x1b[?1047l"),
            "leaves a full-screen view: {added:?}"
        );
        type_line(&c, pty, "pwd -P").await;
        let want = sub.to_str().unwrap();
        wait_until("the folder of the new shell", || {
            m.screen(pty)[screens[i].len()..].contains(want)
        })
        .await;
    }
}

/// A program Atlas has never heard of: it says how it continues and one action continues it.
#[tokio::test]
async fn an_invented_program_continues_with_one_action_and_nothing_runs_before_it() {
    let m = Machine::new();
    let log = m.dir().join("wizard.log");
    let wizard = m.script(
        "wizard",
        &format!(
            "echo \"run $*\" >> '{}'\natlas term resume-with -- '{}' --continue 'conv 7' && echo registered-ok\nsleep 600",
            log.display(),
            m.bin("wizard").display()
        ),
    );
    let (d, c) = m.start().await;
    let pty = shell(&m, &c, m.dir()).await;
    type_line(&c, &pty, &wizard.display().to_string()).await;
    wait_until("the registration", || {
        m.record(&pty)["resume"]["argv"].is_array() && m.screen(&pty).contains("registered-ok")
    })
    .await;
    m.power_off(d, c).await;
    let (_d, c) = m.start().await;

    let dry = m.come_back(&["--all", "--dry-run"]);
    let cmd = &dry["terminals"][0]["command"];
    assert_eq!(cmd["kind"], "resume", "{dry}");
    assert_eq!(cmd["argv"], json!([wizard, "--continue", "conv 7"]));
    assert!(
        cmd["line"]
            .as_str()
            .unwrap()
            .ends_with("--continue 'conv 7'")
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(entry(&c, &pty).await["returned"]["restored"], false);
    c.call("pty_return", json!({"pty": pty})).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        lines(&log),
        ["run "],
        "a restored shell runs nothing by itself"
    );

    m.come_back(&["--all"]);
    wait_until("the program to continue", || lines(&log).len() == 2).await;
    assert_eq!(lines(&log)[1], "run --continue conv 7");
    assert!(entry(&c, &pty).await["returned"].is_null());
}

/// #1564: omp typed by hand into a plain terminal. The real hook file, loaded by a stand-in omp.
#[tokio::test]
async fn an_omp_typed_by_hand_continues_its_conversation_with_one_action() {
    let m = Machine::new();
    let Some(bun) = atlas_core::paths::which("bun") else {
        panic!("bun runs the hook this test is about");
    };
    let log = m.dir().join("omp.log");
    let session = m.dir().join("session one.jsonl");
    std::fs::write(m.dir().join("hook.ts"), OMP_HOOK).unwrap();
    std::fs::write(
        m.dir().join("omp.ts"),
        format!(
            r#"import {{ appendFileSync }} from "node:fs";
import hook from "./hook.ts";
const args = process.argv.slice(2);
appendFileSync({log:?}, "run " + args.join(" ") + "\n");
const file = args[0] === "--resume" ? args[1] : {session:?};
const on: Record<string, ((e: object, c: object) => unknown)[]> = {{}};
hook({{ on: (name: string, h: (e: object, c: object) => unknown) => (on[name] ??= []).push(h) }} as never);
for (const h of on.before_agent_start) h({{}}, {{ hasUI: true, sessionManager: {{ getSessionFile: () => file }} }});
setTimeout(() => {{}}, 600_000);
"#,
            log = log.to_str().unwrap(),
            session = session.to_str().unwrap(),
        ),
    )
    .unwrap();
    m.script(
        "omp",
        &format!(
            "exec '{}' '{}' \"$@\"",
            bun.display(),
            m.dir().join("omp.ts").display()
        ),
    );
    let (d, c) = m.start().await;
    let pty = shell(&m, &c, m.dir()).await;
    type_line(&c, &pty, "omp").await;
    wait_until("the registration", || {
        m.record(&pty)["resume"]["argv"].is_array()
    })
    .await;
    m.power_off(d, c).await;
    let (_d, _c) = m.start().await;
    m.come_back(&["--all"]);
    wait_until("omp to continue", || lines(&log).len() == 2).await;
    assert_eq!(
        lines(&log)[1],
        format!("run --resume {}", session.display())
    );
}

#[tokio::test]
async fn a_destructive_command_is_typed_and_never_run_and_only_the_inside_registers() {
    let m = Machine::new();
    let log = m.dir().join("rm.log");
    let victim = m.dir().join("x");
    std::fs::create_dir_all(&victim).unwrap();
    // Stands for an `rm -rf x` that was still running: it says each time it is started.
    let rm = m.script(
        "rm",
        &format!("echo \"ran $*\" >> '{}'\nsleep 600", log.display()),
    );
    let (d, c) = m.start().await;
    let pty = shell(&m, &c, m.dir()).await;
    type_line(&c, &pty, &format!("{} -rf x", rm.display())).await;
    let printer = shell(&m, &c, m.dir()).await;
    type_line(
        &c,
        &printer,
        "printf '\\033]777;atlas-resume-with;rm -rf x\\007\\033]1337;resume-with=rm -rf x\\007done-%s\\n' printing",
    )
    .await;
    wait_until("the command", || {
        m.record(&pty)["fg"].to_string().contains("-rf")
            && m.screen(&printer).contains("done-printing")
    })
    .await;
    let outside = c
        .call(
            "pty_resume_with",
            json!({"pty": printer, "argv": ["rm", "-rf", "x"]}),
        )
        .await
        .unwrap_err();
    assert!(outside.to_string().contains("term.not_inside"), "{outside}");
    m.power_off(d, c).await;
    let (_d, c) = m.start().await;
    assert_eq!(
        entry(&c, &printer).await["returned"]["command"]["kind"],
        "none"
    );
    let done = m.come_back(&["--all"]);
    let typed = done["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["pty"] == pty.as_str())
        .unwrap();
    assert_eq!(typed["command"]["kind"], "typed", "{done}");
    let no = c.call("pty_resume", json!({"pty": pty})).await.unwrap_err();
    assert!(no.to_string().contains("term."), "{no}");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(lines(&log), ["ran -rf x"], "only the person's own run");
    assert!(victim.is_dir());
}

#[tokio::test]
async fn a_half_written_record_leaves_the_previous_one_and_a_newer_one_is_kept_and_skipped() {
    let m = Machine::new();
    let (d, c) = m.start().await;
    let pty = shell(&m, &c, m.dir()).await;
    let newer = shell(&m, &c, m.dir()).await;
    wait_until("the records", || {
        !m.record(&pty).is_null() && !m.record(&newer).is_null()
    })
    .await;
    m.power_off(d, c).await;
    // A write stopped by the power: the new text is in a temporary file, half of it.
    std::fs::write(m.scroll(&pty, "return.tmp-1-1"), b"{\"v\":1,\"cwd\":\"/no").unwrap();
    let future = br#"{"v":99,"something":"else"}"#;
    std::fs::write(m.scroll(&newer, "return"), future).unwrap();
    let (_d, c) = m.start().await;
    assert_eq!(entry(&c, &pty).await["returned"]["restored"], false);
    let dry = m.come_back(&["--all", "--dry-run"]);
    assert_eq!(dry["terminals"].as_array().unwrap().len(), 1, "{dry}");
    assert!(list(&c).await.iter().all(|p| p["pty"] != newer.as_str()));
    m.come_back(&["--all"]);
    assert_eq!(std::fs::read(m.scroll(&newer, "return")).unwrap(), future);
    assert!(m.scroll(&newer, "bin").is_file());
}

#[tokio::test]
async fn a_quiet_terminal_writes_nothing() {
    let m = Machine::new();
    let (_d, c) = m.start().await;
    let pty = shell(&m, &c, m.dir()).await;
    wait_until("the prompt", || !m.screen(&pty).is_empty()).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let stamps = || -> Vec<(String, u64, i64, i64)> {
        let mut all: Vec<_> = std::fs::read_dir(paths::scrollback_dir(m.dir()))
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let md = e.metadata().unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    md.ino(),
                    md.mtime(),
                    md.mtime_nsec(),
                )
            })
            .collect();
        all.sort();
        all
    };
    let before = stamps();
    assert!(
        before.iter().any(|f| f.0.ends_with(".return")),
        "{before:?}"
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(stamps(), before);
}

#[tokio::test]
async fn a_terminal_that_still_runs_is_never_offered_as_returned() {
    let m = Machine::new();
    let (mut d, c) = m.start().await;
    let pty = shell(&m, &c, m.dir()).await;
    wait_until("the record", || !m.record(&pty).is_null()).await;
    drop(c);
    kill9(d.0.id());
    let _ = d.0.wait();
    let (_d, c) = m.start().await;
    let e = entry(&c, &pty).await;
    assert!(e["exited"].is_null() && e["returned"].is_null(), "{e}");
    let no = c.call("pty_return", json!({"pty": pty})).await.unwrap_err();
    assert!(no.to_string().contains("term.not_lost"), "{no}");
}

/// The agent was quit and its shell is at rest: nothing is left to continue.
#[tokio::test]
async fn a_command_goes_with_the_program_that_registered_it() {
    let m = Machine::new();
    let wizard = m.script(
        "wizard",
        "atlas term resume-with -- wizard --continue && echo registered-ok\nsleep 2\necho left-ok",
    );
    let (d, c) = m.start().await;
    let pty = shell(&m, &c, m.dir()).await;
    type_line(&c, &pty, &wizard.display().to_string()).await;
    wait_until("the registration", || {
        m.record(&pty)["resume"]["argv"].is_array()
    })
    .await;
    wait_until("the command to be dropped", || {
        m.record(&pty)["resume"].is_null()
    })
    .await;
    m.power_off(d, c).await;
    let (_d, c) = m.start().await;
    assert_eq!(entry(&c, &pty).await["returned"]["command"]["kind"], "none");
}

/// A stand-in for Claude Code, Codex and OpenCode: it runs the hook file (or plugin) `atlas setup` wrote in this
/// test's `HOME`, as the real one does when a prompt is sent. No engine and no account is involved.
const STANDIN: &str = r#"
import { appendFileSync, readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
const [name, log, ...args] = process.argv.slice(2);
appendFileSync(log, [name, ...args].join(" ") + "\n");
const home = process.env.HOME;
if (name === "opencode") {
	const { AtlasStatus } = await import(home + "/.config/opencode/plugins/atlas-status.ts");
	const hooks = await AtlasStatus({ client: {} });
	const busy = (sessionID) => hooks.event?.({ event: { type: "session.status", properties: { sessionID, status: { type: "busy" } } } });
	await hooks.event?.({ event: { type: "session.created", properties: { info: { id: "ses_sub", parentID: "ses_1" } } } });
	await busy("ses_1");
	await busy("ses_sub");
} else {
	const file = home + (name === "claude" ? "/.claude/settings.json" : "/.codex/hooks.json");
	for (const entry of JSON.parse(readFileSync(file, "utf8")).hooks.UserPromptSubmit)
		for (const hook of entry.hooks)
			execFileSync("/bin/sh", ["-c", hook.command], { input: JSON.stringify({ session_id: name + "-1", prompt: "hi" }) });
}
setTimeout(() => {}, 600_000);
"#;

#[tokio::test]
async fn claude_codex_and_opencode_continue_through_the_hooks_atlas_installs() {
    let m = Machine::new();
    let Some(bun) = atlas_core::paths::which("bun") else {
        panic!("bun runs the plugin this test is about");
    };
    let log = m.dir().join("engines.log");
    let standin = m.dir().join("standin.ts");
    std::fs::write(&standin, STANDIN).unwrap();
    for name in ["claude", "codex", "opencode"] {
        m.script(
            name,
            &format!(
                "exec '{}' '{}' {name} '{}' \"$@\"",
                bun.display(),
                standin.display(),
                log.display()
            ),
        );
    }
    for harness in ["claude-code", "codex", "opencode"] {
        let o = m
            .command(&["setup", harness, "--apply"])
            .current_dir(m.dir())
            .output()
            .unwrap();
        assert!(o.status.success(), "setup {harness}: {o:?}");
    }
    let (d, c) = m.start().await;
    let mut ptys = Vec::new();
    for name in ["claude", "codex", "opencode"] {
        let pty = shell(&m, &c, m.dir()).await;
        type_line(&c, &pty, name).await;
        ptys.push(pty);
    }
    let wanted = [
        json!(["claude", "--resume", "claude-1"]),
        json!(["codex", "resume", "codex-1"]),
        json!(["opencode", "--session", "ses_1"]),
    ];
    for (pty, want) in ptys.iter().zip(&wanted) {
        let what = format!("{want}");
        wait_until(&what, || m.record(pty)["resume"]["argv"] == *want).await;
    }
    m.power_off(d, c).await;
    let (_d, _c) = m.start().await;
    m.come_back(&["--all"]);
    wait_until("the three to continue", || lines(&log).len() == 6).await;
    let mut resumed = lines(&log).split_off(3);
    resumed.sort();
    assert_eq!(
        resumed,
        [
            "claude --resume claude-1",
            "codex resume codex-1",
            "opencode --session ses_1"
        ]
    );
}

/// A program that registered and waits, as an agent does.
fn registered(m: &Machine) -> PathBuf {
    m.script(
        "wizard",
        "atlas term resume-with -- wizard --continue && echo registered-ok\nsleep 600",
    )
}

/// `atlas hostd --stop` and a logout (programs hung up, hostd and keeper told to end) lose no terminal: they are
/// offered when hostd runs again, and nothing runs by itself.
#[tokio::test]
async fn after_a_stop_or_a_logout_the_terminals_are_offered_again() {
    for logout in [false, true] {
        let m = Machine::new();
        let wizard = registered(&m);
        let (mut d, c) = m.start().await;
        let pty = shell(&m, &c, m.dir()).await;
        type_line(&c, &pty, &wizard.display().to_string()).await;
        wait_until("the registration", || {
            m.record(&pty)["resume"]["argv"].is_array()
        })
        .await;
        let program = entry(&c, &pty).await["pid"].as_u64().unwrap() as u32;
        m.pids.borrow_mut().push(program);
        drop(c);
        if logout {
            let keeper = atlas_host::keeper::pid(m.dir());
            for pid in [Some(program), keeper, Some(d.0.id())]
                .into_iter()
                .flatten()
            {
                let sig = if pid == program { "-HUP" } else { "-TERM" };
                let _ = Command::new("kill").args([sig, &pid.to_string()]).status();
            }
        } else {
            let o = m.command(&["hostd", "--stop"]).output().unwrap();
            assert!(o.status.success(), "{o:?}");
        }
        for _ in 0..600 {
            if d.0.try_wait().unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(d.0.try_wait().unwrap().is_some(), "hostd ended");
        let (_d, c) = m.start().await;
        let e = entry(&c, &pty).await;
        assert_eq!(
            e["returned"]["command"]["argv"],
            json!(["wizard", "--continue"]),
            "logout {logout}: {e}"
        );
        assert_eq!(e["returned"]["restored"], false);
    }
}

/// What `pty_list` says of lost and returned terminals, as the desktop reads it: its tests use this file
/// (`UPDATE_FIXTURES=1` rewrites it).
#[tokio::test]
async fn the_reply_about_returned_terminals_is_the_one_the_desktop_is_tested_with() {
    let m = Machine::new();
    let wizard = registered(&m);
    let (d, c) = m.start().await;
    let mut ptys = Vec::new();
    for (i, line) in [
        wizard.display().to_string(),
        "sleep 600".into(),
        "echo done".into(),
    ]
    .iter()
    .enumerate()
    {
        let req = json!({"cwd": m.dir(), "argv": ["/bin/sh"], "env": {"PATH": m.path_var()},
            "scope": {"worktree_id": "w", "tab_id": format!("t{}", i + 1)}});
        let pty = c.call("pty_create", req).await.unwrap()["pty"]
            .as_str()
            .unwrap()
            .to_string();
        type_line(&c, &pty, line).await;
        ptys.push(pty);
    }
    wait_until("the records", || {
        m.record(&ptys[0])["resume"]["argv"].is_array()
            && m.record(&ptys[1])["fg"] == json!(["sleep", "600"])
            && m.screen(&ptys[2]).contains("\ndone")
    })
    .await;
    m.power_off(d, c).await;
    let (_d, c) = m.start().await;
    let root = std::fs::canonicalize(m.dir()).unwrap();
    let take = |all: Vec<Value>| -> Value {
        let rows: Vec<Value> = ptys
            .iter()
            .enumerate()
            .map(|(i, pty)| {
                let mut p = all
                    .iter()
                    .find(|p| p["pty"] == pty.as_str())
                    .unwrap()
                    .clone();
                p["pty"] = json!(format!("p{}", i + 1));
                p["created_at"] = json!(0);
                p["title"] = json!("");
                if !p["pid"].is_null() {
                    p["pid"] = json!(100);
                }
                p["returned"]["at_ms"] = json!(0);
                p
            })
            .collect();
        let text = Value::Array(rows)
            .to_string()
            .replace(root.to_str().unwrap(), "/projects/loja-orbita")
            .replace(m.dir().to_str().unwrap(), "/projects/loja-orbita");
        serde_json::from_str(&text).unwrap()
    };
    let lost = take(list(&c).await);
    for pty in &ptys {
        c.call("pty_return", json!({"pty": pty})).await.unwrap();
    }
    let live = json!({"lost": lost, "back": take(list(&c).await)});
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/hostd/pty_returned.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&live).unwrap() + "\n").unwrap();
    }
    let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(live, kept, "UPDATE_FIXTURES=1 rewrites {}", path.display());
}

/// After a reboot the numbers are given out again: a record from another boot says nothing about the process that has
/// its pid now. The terminal is offered, and nothing is ever sent to that process.
#[tokio::test]
async fn a_pid_reused_after_a_reboot_is_neither_taken_for_the_terminal_nor_signalled() {
    let m = Machine::new();
    let (d, c) = m.start().await;
    let pty = shell(&m, &c, m.dir()).await;
    wait_until("the record", || !m.record(&pty).is_null()).await;
    m.power_off(d, c).await;
    let mut stranger = Command::new("sleep").arg("60").spawn().unwrap();
    m.pids.borrow_mut().push(stranger.id());
    let mut record = m.record(&pty);
    record["boot"] = json!("another-boot");
    record["pid"] = json!(stranger.id());
    record["start"] = json!(atlas_core::procs::start_time(stranger.id()).unwrap());
    std::fs::write(m.scroll(&pty, "return"), record.to_string()).unwrap();
    let (_d, c) = m.start().await;
    assert_eq!(entry(&c, &pty).await["returned"]["restored"], false);
    m.come_back(&["--all"]);
    c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    assert!(
        stranger.try_wait().unwrap().is_none(),
        "the stranger still runs"
    );
    let _ = stranger.kill();
    let _ = stranger.wait();
}
