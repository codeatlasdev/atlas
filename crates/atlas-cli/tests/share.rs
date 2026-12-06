//! `atlas share` against the real binary (#882), with a fake `cloudflared` (`ATLAS_CLOUDFLARED_BIN`) that records its
//! arguments, prints a quick-tunnel banner and waits. HOME is a temp dir, so `~/.atlas/proxy` is the test's own; this
//! test process stands in for the proxy and for the `atlas dev` that publishes the route.

// A shell script stands in for cloudflared.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use atlas_core::proxy::{Route, Routes};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_atlas");
const URL: &str = "https://quiet-river-1a2b.trycloudflare.com";

struct Env {
    home: tempfile::TempDir,
    project: PathBuf,
    args_file: PathBuf,
    fake: PathBuf,
}

impl Env {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("shop");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join("atlas.yaml"),
            "name: shop\nservices:\n  web: { command: 'true', port: 4100 }\n",
        )
        .unwrap();
        let args_file = home.path().join("cloudflared.args");
        let fake = home.path().join("cloudflared");
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\necho \"$@\" > '{}'\necho 'INF |  {URL}  |' >&2\nexec sleep 600\n",
                args_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env {
            home,
            project,
            args_file,
            fake,
        }
    }

    fn proxy_dir(&self) -> PathBuf {
        self.home.path().join(".atlas/proxy")
    }

    fn atlas(&self, args: &[&str]) -> std::process::Output {
        Command::new(BIN)
            .args(args)
            .arg("--dir")
            .arg(&self.project)
            .env("HOME", self.home.path())
            .env("ATLAS_LANG", "en")
            .env("ATLAS_CLOUDFLARED_BIN", &self.fake)
            .output()
            .unwrap()
    }

    /// The proxy runs (this process's pid) on `port`, and serves `web` under the name `atlas url` gives it.
    fn serve_web(&self, port: u16) -> String {
        std::fs::create_dir_all(self.proxy_dir()).unwrap();
        atlas_core::proxy::write_state(
            &self.proxy_dir(),
            &atlas_core::proxy::State {
                pid: std::process::id(),
                port,
                ..Default::default()
            },
        )
        .unwrap();
        let hostname = json_of(&self.atlas(&["url", "web", "--json"]))["hostname"]
            .as_str()
            .unwrap()
            .to_string();
        self.publish(vec![Route {
            hostname: hostname.clone(),
            port: 4100,
            root: self.project.clone(),
            service: "web".into(),
            owner: 0,
            on_request: false,
        }]);
        hostname
    }

    fn publish(&self, routes: Vec<Route>) {
        Routes::at(self.proxy_dir(), atlas_core::sys::pid_alive)
            .publish(std::process::id(), routes)
            .unwrap();
    }

    fn shares(&self) -> Value {
        std::fs::read(self.project.join(".logs/.shares.json"))
            .map(|b| serde_json::from_slice(&b).unwrap())
            .unwrap_or(Value::Null)
    }
}

fn json_of(out: &std::process::Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn alive(pid: &Value) -> bool {
    atlas_core::sys::pid_alive(pid.as_u64().unwrap() as u32)
}

#[test]
fn a_share_tunnels_to_the_proxy_with_the_services_name_and_closes_when_the_run_stops_serving_it() {
    let env = Env::new();
    let hostname = env.serve_web(7988);

    let share = json_of(&env.atlas(&["share", "web", "--cloudflare", "--detach", "--json"]));
    assert_eq!(share["url"], URL);
    assert_eq!(share["provider"], "cloudflare");
    assert_eq!(share["service"], "web");
    assert!(alive(&share["pid"]), "the share runs in the background");
    let args = std::fs::read_to_string(&env.args_file).unwrap();
    assert!(
        args.contains("--url http://127.0.0.1:7988")
            && args.contains(&format!("--http-host-header {hostname}")),
        "the tunnel goes to the proxy with the service's name as Host: {args}"
    );
    assert_eq!(env.shares()["web"]["url"], URL);

    // Asking again returns the open share instead of a second tunnel.
    let again = json_of(&env.atlas(&["share", "web", "--json"]));
    assert_eq!(again["pid"], share["pid"]);

    // The run stops serving the name: the share closes itself and leaves no record.
    env.publish(vec![]);
    wait_until("the share to end", || !alive(&share["pid"]));
    assert!(env.shares().get("web").is_none(), "{}", env.shares());
}

#[test]
fn stop_closes_an_open_share_and_nothing_is_shared_for_a_service_no_run_serves() {
    let env = Env::new();
    let refused = env.atlas(&["share", "web", "--json"]);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("atlas dev"),
        "the error names the fix: {}",
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(!env.args_file.exists(), "no tunnel was started");

    env.serve_web(7989);
    let share = json_of(&env.atlas(&["share", "web", "--detach", "--json"]));
    let stop = env.atlas(&["share", "web", "--stop"]);
    assert!(
        stop.status.success(),
        "{}",
        String::from_utf8_lossy(&stop.stderr)
    );
    wait_until("the share to end", || !alive(&share["pid"]));
    assert!(env.shares().get("web").is_none(), "{}", env.shares());
    assert!(
        !env.atlas(&["share", "web", "--stop"]).status.success(),
        "nothing left to stop"
    );
}
