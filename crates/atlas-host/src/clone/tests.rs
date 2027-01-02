use super::*;

struct Rig {
    dir: tempfile::TempDir,
    hub: Arc<Hub>,
}

fn git(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=a",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::scratch(&dir.path().join("hostd")).unwrap();
        let src = dir.path().join("remote/shop");
        std::fs::create_dir_all(&src).unwrap();
        git(&src, &["init", "-q"]);
        std::fs::write(src.join("README.md"), "shop\n").unwrap();
        git(&src, &["add", "README.md"]);
        git(&src, &["commit", "-qm", "first"]);
        Self { dir, hub }
    }

    fn path(&self, name: &str) -> String {
        self.dir.path().join(name).to_string_lossy().into_owned()
    }

    fn remote(&self) -> String {
        self.path("remote/shop")
    }

    async fn call(&self, cmd: &str, args: Value) -> Result<Value, String> {
        let cmd: Cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
        handle(&self.hub, cmd, "desktop")
            .await
            .map_err(|f| match f {
                Failure::Coded(c) => c.code.to_string(),
                Failure::Text(t) => t,
            })
    }

    async fn start(&self, source: &str) -> Result<String, String> {
        let v = self
            .call(
                "clone_start",
                json!({"source": source, "parent": self.path("work")}),
            )
            .await?;
        Ok(v["job"].as_str().unwrap().to_string())
    }

    async fn ended(&self, job: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let v = self
                    .call("clone_status", json!({"job": job}))
                    .await
                    .unwrap();
                if v["state"] != "running" {
                    return v;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the clone ends")
    }

    fn left_in_work(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.path().join("work"))
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

/// A server on this machine that answers every request with `reply`, or never answers.
fn server(reply: Option<&'static str>) -> (String, std::sync::mpsc::Receiver<()>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/acme/web.git", listener.local_addr().unwrap());
    let (asked, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let _ = asked.send(());
            match reply {
                Some(reply) => {
                    let _ = stream.write_all(reply.as_bytes());
                }
                None => held.push(stream),
            }
        }
    });
    (url, heard)
}

#[tokio::test]
async fn a_repository_is_cloned_into_the_folder_named_and_nothing_else_is_left() {
    let rig = Rig::new();
    let job = rig.start(&rig.remote()).await.unwrap();
    let end = rig.ended(&job).await;
    assert_eq!(end["state"], "done", "{end}");
    let dest = rig.dir.path().join("work/shop");
    assert_eq!(end["dest"], json!(dest));
    assert_eq!(
        std::fs::read_to_string(dest.join("README.md")).unwrap(),
        "shop\n"
    );
    assert_eq!(rig.left_in_work(), ["shop"]);
}

#[tokio::test]
async fn an_empty_folder_at_the_destination_is_used() {
    let rig = Rig::new();
    std::fs::create_dir_all(rig.dir.path().join("work/shop")).unwrap();
    let job = rig.start(&rig.remote()).await.unwrap();
    assert_eq!(rig.ended(&job).await["state"], "done");
    assert!(rig.dir.path().join("work/shop/README.md").exists());
}

#[tokio::test]
async fn a_folder_with_something_in_it_is_never_touched() {
    let rig = Rig::new();
    let mine = rig.dir.path().join("work/shop/notes.txt");
    std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
    std::fs::write(&mine, "mine").unwrap();
    assert_eq!(rig.start(&rig.remote()).await.unwrap_err(), EXISTS);
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "mine");
    assert_eq!(rig.left_in_work(), ["shop"]);
}

#[tokio::test]
async fn a_clone_already_here_is_offered() {
    let rig = Rig::new();
    let job = rig.start(&rig.remote()).await.unwrap();
    rig.ended(&job).await;
    let plan = rig
        .call(
            "clone_plan",
            json!({"source": rig.remote(), "parent": rig.path("work"), "name": "again"}),
        )
        .await
        .unwrap();
    assert_eq!(plan["taken"], false);
    assert_eq!(plan["existing"], json!([rig.dir.path().join("work/shop")]));
}

#[tokio::test]
async fn a_repository_that_is_not_there_is_said_and_leaves_nothing() {
    let rig = Rig::new();
    let job = rig.start(&rig.path("remote/nothing")).await.unwrap();
    let end = rig.ended(&job).await;
    assert_eq!(end["state"], "failed");
    assert_eq!(end["error"]["code"], NOT_FOUND, "{end}");
    assert_eq!(rig.left_in_work(), Vec::<String>::new());
}

#[tokio::test]
async fn a_server_that_refuses_the_sign_in_is_an_auth_error_without_a_question() {
    let rig = Rig::new();
    let (url, _heard) = server(Some(
        "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"git\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ));
    let job = rig.start(&url).await.unwrap();
    let end = rig.ended(&job).await;
    assert_eq!(end["error"]["code"], AUTH, "{end}");
    assert_eq!(rig.left_in_work(), Vec::<String>::new());
}

#[tokio::test]
async fn cancel_ends_git_and_removes_only_what_the_clone_made() {
    let rig = Rig::new();
    // The person's own empty folder at the destination stays.
    std::fs::create_dir_all(rig.dir.path().join("work/web")).unwrap();
    let (url, heard) = server(None);
    let job = rig.start(&url).await.unwrap();
    tokio::task::spawn_blocking(move || heard.recv_timeout(Duration::from_secs(30)))
        .await
        .unwrap()
        .expect("git reached the server");
    rig.call("clone_cancel", json!({"job": job})).await.unwrap();
    assert_eq!(rig.ended(&job).await["state"], "cancelled");
    assert_eq!(rig.left_in_work(), ["web"]);
}

#[tokio::test]
async fn what_git_would_read_as_an_option_or_a_program_is_refused() {
    let rig = Rig::new();
    let pwned = rig.dir.path().join("pwned");
    for source in [
        format!("--upload-pack=touch {}", pwned.display()),
        format!("ext::sh -c touch% {}", pwned.display()),
        "ssh://-oProxyCommand=id/x.git".into(),
        "git@-oProxyCommand=id:x.git".into(),
        "fd::17/foo".into(),
        "ftp://host/x.git".into(),
        "just-a-word".into(),
        String::new(),
    ] {
        assert_eq!(
            rig.start(&source).await.unwrap_err(),
            BAD_SOURCE,
            "{source}"
        );
    }
    assert!(!pwned.exists());
    assert_eq!(rig.left_in_work(), Vec::<String>::new());
}

#[tokio::test]
async fn a_token_in_the_address_is_refused_and_never_echoed() {
    let rig = Rig::new();
    for source in [
        "https://me:ghp_secretsecret@github.com/acme/web.git",
        "https://ghp_secretsecret@github.com/acme/web.git",
        "ssh://me:secretsecret@host.example/acme/web.git",
    ] {
        let cmd = Cmd::ClonePlan {
            source: source.into(),
            parent: None,
            name: None,
        };
        let Err(Failure::Coded(c)) = handle(&rig.hub, cmd, "desktop").await else {
            panic!("accepted {source}");
        };
        assert_eq!(c.code, SECRET_IN_URL);
        assert!(!format!("{c:?}").contains("secretsecret"));
    }
}

#[test]
fn addresses_people_paste_name_their_repository() {
    for (input, url, name) in [
        ("acme/web", "https://github.com/acme/web.git", "web"),
        (
            "github.com/acme/web",
            "https://github.com/acme/web.git",
            "web",
        ),
        (
            "https://github.com/acme/web/tree/main/src",
            "https://github.com/acme/web.git",
            "web",
        ),
        (
            "git@github.com:acme/web.git",
            "git@github.com:acme/web.git",
            "web",
        ),
        (
            "ssh://git@host.example:2222/acme/web",
            "ssh://git@host.example:2222/acme/web",
            "web",
        ),
        (
            "https://user@dev.azure.com/o/p/_git/web",
            "https://user@dev.azure.com/o/p/_git/web",
            "web",
        ),
    ] {
        let s = parse(input, false).unwrap();
        assert_eq!((s.url.as_str(), s.name.as_str()), (url, name), "{input}");
    }
    assert_eq!(
        parse("acme/web", true).unwrap().url,
        "git@github.com:acme/web.git"
    );
}

#[test]
fn what_git_says_becomes_the_next_step() {
    for (said, code) in [
        (
            "fatal: could not create work tree dir: No space left on device",
            DISK,
        ),
        (
            "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
            AUTH,
        ),
        ("Host key verification failed.", HOST_KEY),
        (
            "fatal: unable to access 'https://x/': Could not resolve host: x",
            NETWORK,
        ),
        ("remote: Repository not found.", NOT_FOUND),
        ("fatal: something new", FAILED),
    ] {
        assert_eq!(classify(said), code, "{said}");
    }
    assert_eq!(
        progress_of("Receiving objects:  45% (9/20), 1.2 MiB | 500 KiB/s"),
        Some(("receive", Some(45)))
    );
}

#[tokio::test]
async fn a_crewmate_cannot_clone_for_the_person() {
    let rig = Rig::new();
    let cmd = Cmd::CloneRepos {};
    let Err(Failure::Coded(c)) = handle(&rig.hub, cmd, "crewmate:lia").await else {
        panic!("allowed");
    };
    assert_eq!(c.code, FORBIDDEN);
}

#[tokio::test]
async fn before_anything_is_typed_a_folder_to_clone_into_is_offered() {
    let rig = Rig::new();
    let v = rig
        .call("clone_plan", json!({"source": " "}))
        .await
        .unwrap();
    assert!(Path::new(v["parent"].as_str().unwrap()).is_absolute());
}

/// hostd exits when idle and is replaced by an upgrade: neither may happen under a clone.
#[tokio::test]
async fn a_running_clone_keeps_hostd_busy_and_is_not_upgraded_away() {
    let rig = Rig::new();
    let (url, _heard) = server(None);
    let job = rig.start(&url).await.unwrap();
    assert_eq!(
        rig.hub.activity().0,
        1,
        "the idle exit sees nothing running"
    );
    #[cfg(unix)]
    {
        let refused =
            crate::upgrade::run(&rig.hub, std::env::current_exe().unwrap().to_str().unwrap())
                .await
                .unwrap_err()
                .to_string();
        assert!(refused.contains("clone"), "{refused}");
        assert_eq!(
            rig.left_in_work().len(),
            1,
            "its folder is still being written"
        );
    }
    rig.call("clone_cancel", json!({"job": job})).await.unwrap();
    rig.ended(&job).await;
    assert_eq!(rig.hub.activity().0, 0);
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_at_the_destination_is_the_persons_and_stays() {
    let rig = Rig::new();
    let empty = rig.dir.path().join("elsewhere");
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::create_dir_all(rig.dir.path().join("work")).unwrap();
    std::os::unix::fs::symlink(&empty, rig.dir.path().join("work/shop")).unwrap();
    assert_eq!(rig.start(&rig.remote()).await.unwrap_err(), EXISTS);
    assert!(
        rig.dir
            .path()
            .join("work/shop")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn a_secret_hidden_elsewhere_in_the_address_is_refused_too() {
    for source in [
        "me:glpat-secretsecret@host.example:owner/repo.git",
        "https://gitlab.example/a/b.git?private_token=glpat-secretsecret",
        "https://host.example/a/b.git#token=secretsecret",
        "https://ghr_secretsecret@host.example/a/b.git",
        "https://sk-secretsecretsecret@host.example/a/b.git",
    ] {
        let Err(Failure::Coded(c)) = parse(source, false) else {
            panic!("accepted {source}");
        };
        assert_eq!(c.code, SECRET_IN_URL, "{source}");
    }
}

#[test]
fn what_a_server_writes_is_bounded_and_carries_no_escape() {
    let progress = Mutex::new(Progress {
        state: "running",
        phase: "connect",
        percent: None,
        error: None,
    });
    let mut said = Said::default();
    said.feed(&vec![b'a'; 1 << 20], &progress);
    assert_eq!(said.pending.len(), LINE_MAX);
    said.feed(
        b"\n\x1b]0;owned\x07fatal: no\nReceiving objects:  45% (9/20)\r",
        &progress,
    );
    assert_eq!(said.lines[1], "]0;ownedfatal: no");
    assert_eq!(progress.lock().percent, Some(45));
}

#[test]
fn ssh_never_asks_unless_the_person_chose_their_own() {
    let env = |own| {
        let cmd = git_command(Path::new("git"), "u", Path::new("d"), own);
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == "GIT_SSH_COMMAND")
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    };
    assert_eq!(env(false).as_deref(), Some("ssh -o BatchMode=yes"));
    assert_ne!(env(true).as_deref(), Some("ssh -o BatchMode=yes"));
}
