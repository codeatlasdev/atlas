//! What every `hostd` suite shares: the real `atlas` binary, a daemon that is killed when it drops, and the waits.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use atlas_host::{HostClient, paths};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

pub const BIN: &str = env!("CARGO_BIN_EXE_atlas");

pub struct Daemon(pub Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Every suite connects as `desktop`, the person's app: an agent running the tests would else be an agent to hostd,
/// which refuses it to type into a terminal it cannot prove is its business.
pub async fn start(dir: &Path) -> (Daemon, HostClient) {
    let child = Command::new(BIN)
        .args(["hostd", "--dir"])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let d = Daemon(child);
    for _ in 0..100 {
        if let Ok(c) = HostClient::connect_dir(dir, "desktop").await {
            return (d, c);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("hostd did not start");
}

pub fn b64(v: &Value) -> String {
    String::from_utf8(B64.decode(v.as_str().unwrap()).unwrap()).unwrap()
}

/// Kills the successor daemon (not our child after a takeover) when the test ends. Only while that pid is still a
/// hostd of `dir`: the daemon may have exited already, and on a loaded machine its pid can be another process's by
/// then (a stray SIGTERM from this guard is the shape of #1281).
pub struct Pid {
    pid: u32,
    dir: std::path::PathBuf,
}

impl Pid {
    pub fn of(pid: u64, dir: &Path) -> Self {
        Self {
            pid: pid as u32,
            dir: dir.to_path_buf(),
        }
    }
}

impl Drop for Pid {
    fn drop(&mut self) {
        let Ok(out) = Command::new("ps")
            .args(["-o", "command=", "-p", &self.pid.to_string()])
            .output()
        else {
            return;
        };
        let cmd = String::from_utf8_lossy(&out.stdout);
        // The dir's own name, not its path: macOS may show `/private/var/…` for a `/var/…` temp dir.
        let name = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        if !name.is_empty() && cmd.contains(" hostd") && cmd.contains(&*name) {
            let _ = Command::new("kill").arg(self.pid.to_string()).status();
        }
    }
}

pub async fn connect_retry(dir: &Path, pid_not: u64) -> HostClient {
    for _ in 0..200 {
        if let Ok(c) = HostClient::connect_dir(dir, "desktop").await
            && let Ok(i) = c.call("info", json!({})).await
            && i["pid"].as_u64() != Some(pid_not)
        {
            return c;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("successor hostd did not come up");
}

/// Start `atlas hostd --dir <dir>` with extra env, without waiting for it.
pub fn spawn_with(dir: &Path, env: &[(&str, &str)]) -> Daemon {
    let mut cmd = Command::new(BIN);
    cmd.args(["hostd", "--dir"])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // A crew server looks for its engines in `$HOME/.local/bin` and friends before `PATH`: left with the developer's
    // home, it asks their real `claude` whether it is signed in, not the test's fake (#1551).
    if env.iter().any(|(k, _)| *k == "ATLAS_CREW_HOST") {
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        cmd.env("HOME", &home)
            .env("CLAUDE_CONFIG_DIR", home.join(".claude"));
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    Daemon(cmd.spawn().unwrap())
}

/// Wait until the terminal has exited, as its own info says.
pub async fn wait_exited(c: &HostClient, pty: &str) {
    for _ in 0..200 {
        if !c.call("pty_info", json!({"pty": pty})).await.unwrap()["exited"].is_null() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{pty} never exited");
}

pub async fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

/// Connect once the daemon really serves. The socket file appears at `bind`, before `listen`
/// and the token are ready, so "the file exists" raced into `connection refused` under load
/// (it failed the v1.5.0-alpha.9 release run).
pub async fn connect_when_up(dir: &Path) -> HostClient {
    connect_when_up_as(dir, "desktop").await
}

/// [`connect_when_up`] under the name `client`. `desktop` is the person's own app wherever the tests run: any other name
/// is an agent's when an agent runs them, and hostd refuses it what is the person's to decide.
pub async fn connect_when_up_as(dir: &Path, client: &str) -> HostClient {
    for _ in 0..200 {
        if let Ok(c) = HostClient::connect_dir(dir, client).await {
            return c;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("hostd never accepted a client in {}", dir.display());
}

pub fn hostd_cmd(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(BIN)
        .arg("hostd")
        .args(args)
        .arg("--dir")
        .arg(dir)
        .env_remove("ATLAS_UPDATE_PROGRESS")
        .env("ATLAS_LANG", "en")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Send one hook event the way `atlas hook` does (raw HTTP to the published port), with
/// the published token unless `token` overrides it; the raw response.
pub fn post_hook(dir: &Path, agent: &str, body: &Value, token: Option<&str>) -> String {
    use std::io::{Read, Write};
    let env = std::fs::read_to_string(paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .to_string()
    };
    let body = body.to_string();
    let mut s =
        std::net::TcpStream::connect(("127.0.0.1", get("ATLAS_HOOK_PORT").parse::<u16>().unwrap()))
            .unwrap();
    write!(
        s,
        "POST /hook/{agent} HTTP/1.1\r\nHost: x\r\nX-Atlas-Hook-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        token.map_or_else(|| get("ATLAS_HOOK_TOKEN"), str::to_string),
        body.len()
    )
    .unwrap();
    let mut r = String::new();
    let _ = s.read_to_string(&mut r);
    r
}

/// The engines hostd may start: in a test every one of them is under the test's folder, never the person's.
pub const ENGINES: [&str; 4] = ["claude", "codex", "omp", "opencode"];

/// A home of the test's own under `root`, and the environment a hostd with it is started with: every login shell hostd
/// may ask for the `PATH` puts `root/bin` first, everything an engine keeps is in there, and it has no network. A fake
/// of each engine is in `root/bin` (one that fails; a test writes its own over it). Panics, naming the path, when an
/// engine would still be found outside `root`.
pub fn fake_home(root: &Path) -> Vec<(&'static str, String)> {
    let env = write_home(root);
    assert_engines_fake(root, &env);
    env
}

pub fn write_home(root: &Path) -> Vec<(&'static str, String)> {
    let (home, bin) = (root.join("home"), root.join("bin"));
    for d in [&home.join(".config/fish"), &bin] {
        std::fs::create_dir_all(d).unwrap();
    }
    for engine in ENGINES {
        let program = bin.join(engine);
        if !program.exists() {
            script(&program, "exit 1");
        }
    }
    let at = bin.display();
    for rc in [
        ".zshenv",
        ".zshrc",
        ".zprofile",
        ".profile",
        ".bash_profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(rc), format!("export PATH=\"{at}:$PATH\"\n")).unwrap();
    }
    std::fs::write(
        home.join(".config/fish/config.fish"),
        format!("set -gx PATH {at} $PATH\n"),
    )
    .unwrap();
    let under = |d: &str| home.join(d).to_string_lossy().into_owned();
    let dead = "http://127.0.0.1:1".to_string();
    let mut env = vec![
        ("HOME", home.to_string_lossy().into_owned()),
        ("CODEX_HOME", under(".codex")),
        ("CLAUDE_CONFIG_DIR", under(".claude")),
        ("PI_CODING_AGENT_DIR", under(".omp/agent")),
        ("XDG_CONFIG_HOME", under(".config")),
        ("XDG_DATA_HOME", under(".local/share")),
        ("XDG_STATE_HOME", under(".local/state")),
        ("XDG_CACHE_HOME", under(".cache")),
        ("SHELL", "/bin/sh".to_string()),
        (
            "PATH",
            format!("{at}:{}", std::env::var("PATH").unwrap_or_default()),
        ),
        ("NO_PROXY", "127.0.0.1,localhost".to_string()),
    ];
    for proxy in [
        "http_proxy",
        "https_proxy",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
    ] {
        env.push((proxy, dead.clone()));
    }
    env
}

pub fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Ask what hostd would: the same lookup, in a process with the same environment.
pub fn assert_engines_fake(root: &Path, env: &[(&'static str, String)]) {
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "common::engine_paths_probe",
            "--ignored",
            "--nocapture",
        ])
        .envs(env.iter().map(|(k, v)| (*k, v)))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let found: Vec<(&str, &str)> = said
        .lines()
        .filter_map(|l| l.split_once("engine-path ")?.1.split_once(' '))
        .collect();
    assert_eq!(found.len(), ENGINES.len(), "{out:?}");
    for (engine, path) in found {
        assert!(
            Path::new(path).starts_with(root),
            "hostd would start {engine} from {path}, outside the test's folder {}",
            root.display()
        );
    }
}

#[test]
#[ignore = "the child of assert_engines_fake"]
fn engine_paths_probe() {
    for engine in ENGINES {
        if let Some(path) = atlas_core::login_env::which(engine) {
            println!("engine-path {engine} {}", path.display());
        }
    }
}

#[test]
fn a_sandbox_whose_shells_put_another_engine_first_refuses_to_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("sandbox");
    let env = write_home(&root);
    // What a shell config of the machine does when the sandbox lacks its own: another engine comes first.
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    script(&outside.join("codex"), "exit 1");
    let at = outside.display();
    for rc in [".zshrc", ".profile", ".bash_profile", ".bashrc"] {
        std::fs::write(
            root.join("home").join(rc),
            format!("export PATH=\"{at}:$PATH\"\n"),
        )
        .unwrap();
    }
    std::fs::write(
        root.join("home/.config/fish/config.fish"),
        format!("set -gx PATH {at} $PATH\n"),
    )
    .unwrap();
    let refused = std::panic::catch_unwind(|| assert_engines_fake(&root, &env))
        .expect_err("it would start the other codex");
    let why = refused.downcast_ref::<String>().unwrap();
    assert!(
        why.contains(&outside.join("codex").display().to_string()),
        "{why}"
    );
}
