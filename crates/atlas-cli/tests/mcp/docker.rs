//! #1572 through the real binary: `atlas dev --detach` with Docker off, then `atlas_start_service` and
//! `atlas_restart_service` of a compose service over `atlas mcp`. `docker` is a script found through the fake
//! HOME's shell rc files; `DOCKER_HOST` points at a closed port, so a real docker could reach no daemon.

use super::*;
use std::net::TcpListener;

struct Compose {
    _tmp: tempfile::TempDir,
    fake: PathBuf,
    proj: PathBuf,
    envs: Vec<(String, String)>,
    _port: TcpListener,
}

impl Compose {
    fn new() -> Self {
        let tmp = tempfile::TempDir::new().unwrap();
        let (home, fake, proj) = (
            tmp.path().join("home"),
            tmp.path().join("fake"),
            tmp.path().join("proj"),
        );
        for dir in [&home.join(".config/fish"), &fake, &proj] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let docker = fake.join("docker");
        std::fs::write(
            &docker,
            format!(
                "#!/bin/sh\ncd '{}'\necho \"$*\" >> calls\nif [ \"$1\" = version ]; then [ -f up ] && exit 0; echo 'Cannot connect to the Docker daemon' >&2; exit 1; fi\nexit 0\n",
                fake.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
        let export = format!("export PATH=\"{}:$PATH\"\n", fake.display());
        for rc in [
            ".bashrc",
            ".bash_profile",
            ".profile",
            ".zshrc",
            ".zprofile",
        ] {
            std::fs::write(home.join(rc), &export).unwrap();
        }
        std::fs::write(
            home.join(".config/fish/config.fish"),
            format!("set -gx PATH {} $PATH\n", fake.display()),
        )
        .unwrap();
        let port = TcpListener::bind("127.0.0.1:0").unwrap();
        std::fs::write(proj.join("compose.yml"), "services: {}\n").unwrap();
        std::fs::write(
            proj.join("atlas.yaml"),
            format!(
                "name: compose\ninfra:\n  compose_file: compose.yml\nservices:\n  postgres:\n    port: {}\n  api:\n    command: sleep 60\n    depends_on: [postgres]\n",
                port.local_addr().unwrap().port()
            ),
        )
        .unwrap();
        let envs = [
            ("HOME", home.display().to_string()),
            ("ZDOTDIR", home.display().to_string()),
            (
                "XDG_CONFIG_HOME",
                home.join(".config").display().to_string(),
            ),
            ("PATH", format!("{}:/usr/bin:/bin", fake.display())),
            ("DOCKER_HOST", "tcp://127.0.0.1:1".to_string()),
            ("ATLAS_LANG", "en".to_string()),
            ("ATLAS_PROXY", "0".to_string()),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .to_vec();
        Self {
            _tmp: tmp,
            fake,
            proj,
            envs,
            _port: port,
        }
    }

    fn atlas(&self, args: &[&str]) {
        let status = Command::new(BIN)
            .args(args)
            .args(["--dir", self.proj.to_str().unwrap()])
            .envs(self.envs.iter().cloned())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "atlas {args:?}");
    }

    fn state(&self, name: &str) -> String {
        let text = std::fs::read_to_string(self.proj.join(".logs/.tui-status.json"));
        let status: Value = serde_json::from_str(&text.unwrap_or_default()).unwrap_or_default();
        status["services"][name]["state"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn ups(&self) -> usize {
        std::fs::read_to_string(self.fake.join("calls"))
            .unwrap_or_default()
            .matches(" up -d")
            .count()
    }

    fn wait(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + HANG;
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "never: {what}\n{}\n{}",
                std::fs::read_to_string(self.proj.join(".logs/.tui-status.json"))
                    .unwrap_or_default(),
                std::fs::read_to_string(self.fake.join("calls")).unwrap_or_default(),
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Compose {
    fn drop(&mut self) {
        let _ = Command::new(BIN)
            .args(["down", "--dir", self.proj.to_str().unwrap()])
            .envs(self.envs.iter().cloned())
            .output();
    }
}

#[test]
fn start_and_restart_of_a_compose_service_over_mcp_run_compose_up() {
    let c = Compose::new();
    c.atlas(&["dev", "--detach"]);
    c.wait("postgres failed", |c| c.state("postgres") == "failed");
    assert_eq!(c.ups(), 0);

    let envs: Vec<(&str, &str)> = c
        .envs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut mcp =
        McpClient::spawn_with_env(&["mcp", "--dir", c.proj.to_str().unwrap()], None, &envs);
    mcp.handshake();
    let mut call = |tool: &str| {
        let (error, text) = mcp.call(tool, json!({"service": "postgres"}));
        assert!(!error, "{tool}: {text}");
    };
    // Stopped first: the watcher never starts a stopped service, so what starts it is the call.
    call("atlas_stop_service");
    c.wait("postgres off", |c| c.state("postgres") == "disabled");
    std::fs::write(c.fake.join("up"), "").unwrap();

    call("atlas_start_service");
    c.wait("postgres and api up", |c| {
        c.state("postgres") == "running" && c.state("api") == "running"
    });
    assert_eq!(c.ups(), 1);

    call("atlas_restart_service");
    c.wait("compose up again", |c| {
        c.ups() == 2 && c.state("postgres") == "running"
    });
}
