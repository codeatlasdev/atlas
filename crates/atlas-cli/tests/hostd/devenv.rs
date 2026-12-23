//! A crewmate's own dev environment with the real binary (W4, #695): a real hostd, a real crewmate on a repository, an
//! agent that talks to the real `atlas mcp --crewmate`, and real services (python listeners) started by the real
//! runtime. The agent is a shell script found first on the PATH hostd gives it; everything else is Atlas.
//!
//! * a zelvo-like crewmate (a profile listing `redis`, `server` and `web`) starts the three for its work tree, runs
//!   its end-to-end check against them, and they stop when its task ends;
//! * they run on the ports of the task's own offset, never the ones written in `atlas.yaml`;
//! * a service the profile does not list, and any service of an ac-like repository (a profile that lists none), is
//!   refused with the reason.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::*;

const HANG: Duration = atlas_core::scaling::HANG;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
}

/// A repository `name` under `root` with `atlas.yaml` (three python listeners on `ports`) and `profile` as its
/// `.atlas/crew.yaml`.
fn repo(root: &Path, name: &str, ports: [u16; 3], profile: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(dir.join(".atlas")).unwrap();
    let service = |n: &str, port: u16| {
        format!(
            "  {n}:\n    command: python3 web.py ${{self.port}}\n    port: {port}\n"
        )
    };
    // Not `python3 -m http.server`: its name lookup takes 35 s on the macOS CI runners.
    std::fs::write(dir.join("web.py"), include_str!("../common/web.py")).unwrap();
    std::fs::write(
        dir.join("atlas.yaml"),
        format!(
            "name: {name}\nproxy: false\nservices:\n{}{}{}",
            service("redis", ports[0]),
            service("server", ports[1]),
            service("web", ports[2])
        ),
    )
    .unwrap();
    std::fs::write(dir.join(".atlas/crew.yaml"), profile).unwrap();
    // The runtime's own files are not the work.
    std::fs::write(dir.join(".gitignore"), ".logs/\n").unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    git(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(
        &dir,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    dir
}

/// A port nothing holds, and nothing holds `+ 100` either (the port the task's offset moves it to).
fn base_port() -> common_ports::Lease {
    loop {
        let lease = common_ports::reserve();
        let p = lease.port();
        if p < 29_000 && TcpListener::bind(("127.0.0.1", p + 100)).is_ok() {
            return lease;
        }
    }
}

/// `reserve_port` of the other suites, which this one cannot import: a port in a range no OS hands out, claimed by a
/// file so that no other test takes it.
mod common_ports {
    use std::net::TcpListener;

    pub struct Lease {
        port: u16,
        claim: std::path::PathBuf,
    }

    impl Lease {
        pub fn port(&self) -> u16 {
            self.port
        }
    }

    impl Drop for Lease {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.claim);
        }
    }

    pub fn reserve() -> Lease {
        let dir = std::env::temp_dir().join("atlas-test-ports");
        std::fs::create_dir_all(&dir).unwrap();
        let start = (std::process::id() as u64)
            .wrapping_mul(2_654_435_761)
            .wrapping_add(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .subsec_nanos() as u64,
            );
        for i in 0..10_000u64 {
            let port = 20_000 + (start.wrapping_add(i) % 10_000) as u16;
            let claim = dir.join(port.to_string());
            if std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&claim)
                .is_err()
            {
                continue;
            }
            if TcpListener::bind(("127.0.0.1", port)).is_ok() {
                return Lease { port, claim };
            }
            let _ = std::fs::remove_file(&claim);
        }
        panic!("no free port");
    }
}

/// Stops the stack of each work tree when the test ends, however it ends.
struct Stacks(Vec<PathBuf>);

impl Drop for Stacks {
    fn drop(&mut self) {
        for dir in &self.0 {
            let _ = Command::new(BIN).args(["down", "--dir"]).arg(dir).output();
        }
    }
}

fn up(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(500),
    )
    .is_ok()
}

/// The text of the one tool result the agent saved to `file`.
fn answer(out: &Path, file: &str) -> (String, bool) {
    let text = std::fs::read_to_string(out.join(file))
        .unwrap_or_else(|e| panic!("the agent saved no {file}: {e}"));
    let v: Value = serde_json::from_str(text.lines().next().unwrap_or_default())
        .unwrap_or_else(|e| panic!("{file}: {e}: {text}"));
    if let Some(e) = v["error"]["message"].as_str() {
        return (e.to_string(), true);
    }
    (
        v["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        v["result"]["isError"] == true,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_starts_the_profiles_services_on_its_own_ports_and_they_stop_with_its_task() {
    if !Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        eprintln!("SKIP: python3 is not installed, the services cannot run");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let leases = [base_port(), base_port(), base_port()];
    let ports = [leases[0].port(), leases[1].port(), leases[2].port()];
    let zelvo = repo(
        tmp.path(),
        "zelvo",
        ports,
        "gate: exit 0\nservices: [redis, server, web]\n",
    );
    let ac = repo(tmp.path(), "ac", ports, "gate: exit 0\nservices: []\n");
    let _stacks = Stacks(vec![zelvo.clone(), ac.clone()]);

    // The agent: found on the PATH hostd gives it, in place of `claude`.
    let out = tmp.path().join("out");
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let script = format!(
        r#"#!/bin/sh
# The hook endpoint of the task: where hostd is, and the token that opens its routes.
[ -f "$ATLAS_HOOK_ENDPOINT" ] && . "$ATLAS_HOOK_ENDPOINT"
export ATLAS_HOOK_PORT ATLAS_HOOK_TOKEN
CID=$(printf '%s' "$ATLAS_PANE_KEY" | cut -d: -f2)
OUT='{out}'
call() {{
  printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\"name\":\"$1\",\"arguments\":$2}}}}" | '{atlas}' mcp --crewmate "$CID"
}}
case "$(basename "$PWD")" in
zelvo)
  echo "$ATLAS_PORT_OFFSET" > "$OUT/zelvo-offset"
  # The first start brings the runner up; the other two are started together, and all three are waited for together:
  # on a loaded runner one listener took 34 s to bind, and one after the other that was a minute and a half.
  echo "$(date +%s) start" > "$OUT/timing"
  call atlas_start_service '{{"service":"redis"}}' > "$OUT/zelvo-start-redis"
  echo "$(date +%s) redis started (the runner is up)" >> "$OUT/timing"
  for s in server web; do
    call atlas_start_service "{{\"service\":\"$s\"}}" > "$OUT/zelvo-start-$s" &
  done
  wait
  echo "$(date +%s) server and web started" >> "$OUT/timing"
  for s in redis server web; do
    call atlas_wait_ready "{{\"service\":\"$s\",\"timeout_s\":{wait_secs}}}" > "$OUT/zelvo-ready-$s" &
  done
  wait
  echo "$(date +%s) all ready" >> "$OUT/timing"
  call atlas_status '{{}}' > "$OUT/zelvo-status"
  # its end-to-end check: a command that hits the services of its own work tree
  if curl -sf "http://127.0.0.1:$(({server} + ATLAS_PORT_OFFSET))/" >/dev/null \
     && curl -sf "http://127.0.0.1:$(({web} + ATLAS_PORT_OFFSET))/" >/dev/null \
     && curl -sf "http://127.0.0.1:$(({redis} + ATLAS_PORT_OFFSET))/" >/dev/null; then echo ok > "$OUT/e2e"; fi
  # the ports written in atlas.yaml belong to nobody
  if curl -s --max-time 2 "http://127.0.0.1:{server}/" >/dev/null; then echo bound > "$OUT/written-port"; fi
  call atlas_start_service '{{"service":"worker"}}' > "$OUT/zelvo-worker"
  ;;
ac)
  call atlas_start_service '{{"service":"server"}}' > "$OUT/ac-server"
  ;;
esac
curl -s -X POST "http://127.0.0.1:$ATLAS_HOOK_PORT/hook/claude" -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" \
  -H 'Content-Type: application/json' \
  -d "{{\"pane_key\":\"$ATLAS_PANE_KEY\",\"payload\":{{\"event\":\"agent_end\",\"will_continue\":false,\"text\":\"done\"}}}}"
exit 0
"#,
        out = out.display(),
        atlas = BIN,
        redis = ports[0],
        server = ports[1],
        web = ports[2],
        // The ceiling for a service to bind on a loaded runner (a hang detector, not a budget): the three are waited
        // for at once, so this is the whole wait, and it ends before nextest's own three-minute limit.
        wait_secs = HANG.as_secs() * 3 / 2,
    );
    let claude = bin.join("claude");
    std::fs::write(&claude, script).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let dir = tmp.path().join("hostd");
    // A home of its own: the PATH an agent runs with is the login shell's, which in the real home finds the real
    // `claude` (and the user's `~/.atlas`) before the script above.
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let _d = spawn_with(
        &dir,
        &[
            ("HOME", home.to_str().unwrap()),
            ("ATLAS_CREW_HOST", "1"),
            (
                "ATLAS_CREW_SPAWN_SOCK",
                tmp.path().join("absent.sock").to_str().unwrap(),
            ),
            ("PATH", &path),
        ],
    );
    let client = connect_when_up(&dir).await;
    let mut tasks = vec![];
    for (name, project) in [("Zelvo", &zelvo), ("Ac", &ac)] {
        let id = client
            .call(
                "crewmate_create",
                json!({"name": name, "role": "r", "agent": "claude", "approval": "auto",
                       "project": {"kind": "path", "path": project.to_string_lossy()}}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let task = client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "work", "source": "test"}),
            )
            .await
            .unwrap()["task"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        tasks.push((id, task));
    }
    for (id, task) in &tasks {
        let start = std::time::Instant::now();
        loop {
            let v = client
                .call("crewmate_tasks", json!({"id": id, "limit": 5}))
                .await
                .unwrap();
            let t = v["tasks"]
                .as_array()
                .and_then(|l| l.iter().find(|t| t["id"] == *task))
                .cloned()
                .unwrap_or_default();
            match t["state"].as_str() {
                Some("done") => break,
                Some("failed" | "cancelled") => panic!("the task ended badly: {t}"),
                _ => {}
            }
            if start.elapsed() >= HANG * 2 {
                let saved: Vec<String> = std::fs::read_dir(&out)
                    .unwrap()
                    .flatten()
                    .map(|e| {
                        format!(
                            "{}: {}",
                            e.file_name().to_string_lossy(),
                            std::fs::read_to_string(e.path()).unwrap_or_default()
                        )
                    })
                    .collect();
                panic!(
                    "never done: {t}\nwhat the agent saved:\n{}",
                    saved.join("\n")
                );
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    // The profile's three services ran for the zelvo work tree, on the task's own offset.
    let offset: u16 = std::fs::read_to_string(out.join("zelvo-offset"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(offset >= 100 && offset.is_multiple_of(100), "{offset}");
    for s in ["redis", "server", "web"] {
        let (text, err) = answer(&out, &format!("zelvo-ready-{s}"));
        assert!(!err, "{s} did not come up: {text}");
    }
    let (status, _) = answer(&out, "zelvo-status");
    for (name, base) in [("redis", ports[0]), ("server", ports[1]), ("web", ports[2])] {
        assert!(
            status.contains(&format!("\"port\": {}", base + offset)),
            "{name} is on port {} (its base {base} plus the offset): {status}",
            base + offset
        );
    }
    // The end-to-end check reached them, and the port written in atlas.yaml was never bound.
    assert_eq!(
        std::fs::read_to_string(out.join("e2e"))
            .unwrap_or_default()
            .trim(),
        "ok",
        "the agent's check did not reach its services"
    );
    assert!(
        !out.join("written-port").exists(),
        "a service took the port atlas.yaml names"
    );
    // A service the profile does not list is refused, naming the ones it lists.
    let (denied, _) = answer(&out, "zelvo-worker");
    assert!(
        denied.contains("worker is not a service") && denied.contains("redis, server, web"),
        "{denied}"
    );
    // ac lists none: every start is refused with the reason, and nothing ran in its tree.
    let (denied, _) = answer(&out, "ac-server");
    assert!(
        denied.contains("lists no services") && denied.contains(".atlas/crew.yaml"),
        "{denied}"
    );
    assert!(
        !ac.join(".logs").join("atlas.sock").exists(),
        "nothing started in ac's tree"
    );

    // They stop when the task ends: the runtime's own stop leaves no listener and no runner.
    for base in ports {
        wait_for(&format!("the service on {} to stop", base + offset), || {
            !up(base + offset)
        })
        .await;
    }
    wait_for("the runner of the zelvo tree to go", || {
        !zelvo.join(".logs").join("atlas.sock").exists()
    })
    .await;
}
