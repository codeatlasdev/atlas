//! The crew server's GitHub App through a real hostd and a fake GitHub on loopback (#643, #644): the commands as a
//! client sends them (and the payloads the desktop reads, written as fixtures), and what a crewmate's agent gets: a git
//! credential helper and a bot identity in its environment, never a token, and a token from hostd for each git operation.
//! Regenerate the desktop fixture: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::github_app

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};
use crate::crew::github::app::fake;
use crate::crew::github::app::helper;

/// Points the app's HTTP at a fake GitHub for as long as it lives. Hold [`lock_agent_bin`] too: the seam is process-wide.
struct Base;

impl Base {
    fn set(url: &str) -> Self {
        *crate::crew::github::app::TEST_API_BASE.lock() = Some(url.to_string());
        Self
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        *crate::crew::github::app::TEST_API_BASE.lock() = None;
        // The fake engine of a test lives in its temp dir: left set, the next test would start a path that is gone.
        crate::crew::engine::set_test_engine_bin(None);
    }
}

async fn fake_github() -> (fake::Fake, Arc<AtomicUsize>) {
    let mints = Arc::new(AtomicUsize::new(0));
    let in_an_hour = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_hours(1))
        .unwrap();
    let f = fake::serve(fake::github(mints.clone(), in_an_hour.to_string())).await;
    (f, mints)
}

fn coded(e: &anyhow::Error) -> (&'static str, Value) {
    let c = e
        .downcast_ref::<atlas_core::progress::Coded>()
        .unwrap_or_else(|| panic!("not a coded failure: {e}"));
    (c.code, Value::Object(c.args.clone()))
}

// Contract with the desktop (`testdata/crew/crew_github_app.json`): the manifest it posts to
// GitHub and the status it renders, as a real hostd answers them over the wire; and the coded failures of the flow.
#[tokio::test(flavor = "multi_thread")]
async fn the_app_commands_over_the_wire_and_their_desktop_fixture() {
    let _lock = lock_agent_bin().await;
    let (gh, _) = fake_github().await;
    let _base = Base::set(&gh.base);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;

    let none = client
        .call("crew_github_app_status", json!({}))
        .await
        .unwrap();
    assert_eq!(none, json!({"app": null}));

    let user = client
        .call(
            "crew_github_app_manifest",
            json!({"owner_kind": "user", "server_name": "my box"}),
        )
        .await
        .unwrap();
    let org = client
        .call(
            "crew_github_app_manifest",
            json!({"owner_kind": "org", "org": "acme", "workflows": true, "server_name": "my box"}),
        )
        .await
        .unwrap();
    assert_eq!(user["post_url"], "https://github.com/settings/apps/new");
    assert_eq!(user["manifest"]["public"], false);
    assert!(
        user["manifest"]["default_permissions"]
            .get("workflows")
            .is_none()
    );
    assert_eq!(org["manifest"]["default_permissions"]["workflows"], "write");
    assert_eq!(org["server_name"], "my box");

    // A bad org is a coded failure the desktop shows in its own words.
    let e = client
        .call(
            "crew_github_app_manifest",
            json!({"owner_kind": "org", "org": "a/b"}),
        )
        .await
        .unwrap_err();
    assert_eq!(coded(&e).0, "hostd.invalid_argument");

    // A code GitHub has already used.
    let e = client
        .call("crew_github_app_convert", json!({"code": "oldcode"}))
        .await
        .unwrap_err();
    assert_eq!(coded(&e), ("crew.github_app.code_expired", json!({})));

    let converted = client
        .call("crew_github_app_convert", json!({"code": "goodcode"}))
        .await
        .unwrap();
    let status = client
        .call("crew_github_app_status", json!({}))
        .await
        .unwrap();
    assert_eq!(converted, status);
    let text = status.to_string();
    for secret in [
        fake::WEBHOOK_SECRET,
        fake::CLIENT_SECRET,
        "PRIVATE KEY",
        "\"pem\"",
    ] {
        assert!(!text.contains(secret), "status leaks {secret}");
    }

    // The key is in the file only the crew user reads, and in no reply.
    let file = dir.join("github-app.json");
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("PRIVATE KEY")
    );

    let e = client
        .call("crew_github_app_convert", json!({"code": "goodcode"}))
        .await
        .unwrap_err();
    assert_eq!(coded(&e).0, "crew.github_app.exists");

    super::contract::check(
        "crew_github_app.json",
        &json!({
            "manifest_user": user,
            "manifest_org_with_workflows": org,
            "status": status,
            "status_without_app": none,
            "errors": {
                "code_expired": {"code": "crew.github_app.code_expired", "args": {}},
                "exists": {"code": "crew.github_app.exists", "args": {}},
            },
        }),
    );

    client
        .call("crew_github_app_remove", json!({}))
        .await
        .unwrap();
    assert!(!file.exists());
    let e = client
        .call("crew_github_app_remove", json!({}))
        .await
        .unwrap_err();
    assert_eq!(coded(&e).0, "crew.github_app.none");
    assert_eq!(
        client
            .call("crew_github_app_status", json!({}))
            .await
            .unwrap(),
        json!({"app": null})
    );
}

// A crewmate already working when the person sets up the app: the environment it was started with (no app then) asks
// hostd at its next git operation.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_started_before_the_app_gets_its_token_once_the_app_is_there() {
    let _lock = lock_agent_bin().await;
    let (gh, _) = fake_github().await;
    let _base = Base::set(&gh.base);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let config = tmp.path().join("gitconfig");
    std::fs::write(&config, "").unwrap();
    let _server = Server::set(device_gh(tmp.path()), config);
    let client = daemon(&dir).await;
    let id = super::fixture::create_crewmate(&client, "Early").await;
    let hub = super::fixture::hub_of(&dir).await;
    let mut live = crate::crew::store::Task::new("test", "look");
    live.state = crate::crew::store::TaskState::Running;
    hub.crew.store.append_task(&id, &live).unwrap();
    hub.crew.runners.test_set_running(&id, &live.id, true);
    let pane = format!("crew:{id}:{}", live.id);
    let mut env: BTreeMap<String, String> = crate::crew::github::app::agent_env(&hub, &id, &pane)
        .await
        .into_iter()
        .collect();
    // `gh`'s shim directory is already first on its `PATH`, empty until there is an app.
    let shims = std::path::PathBuf::from(env["PATH"].split(':').next().unwrap());
    assert!(
        shims.ends_with("shims") && !shims.join("gh").exists(),
        "{shims:?}"
    );
    env.insert("ATLAS_PANE_KEY".into(), pane);
    env.insert("ATLAS_CREWMATE_ID".into(), id.clone());
    env.insert(
        "ATLAS_HOOK_PORT".into(),
        crate::crew::runner::prompt::load_hook_endpoint(&hub.dir)
            .0
            .to_string(),
    );
    env.insert(
        "ATLAS_HOOK_TOKEN".into(),
        hub.crew.task_hooks.issue(&id, &live.id).unwrap(),
    );

    fake::install_app(&dir);
    let out = tokio::task::spawn_blocking(move || {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        helper::get(
            "protocol=https\nhost=github.com\npath=acme/web.git\n\n".as_bytes(),
            &mut out,
            &mut err,
            |k: &str| env.get(k).cloned(),
        )
        .unwrap();
        String::from_utf8(out).unwrap() + &String::from_utf8(err).unwrap()
    })
    .await
    .unwrap();
    assert!(out.contains("password=ghs_token_1"), "{out}");
}

// What a crewmate gets: the helper and the bot in its environment, no token anywhere in it; the token comes from
// hostd, through the crewmate's own authenticated route, scoped to the repo git names, one operation at a time.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmates_env_has_the_helper_and_the_bot_but_never_a_token_and_hostd_answers_the_helper()
{
    let _lock = lock_agent_bin().await;
    let (gh, mints) = fake_github().await;
    let _base = Base::set(&gh.base);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    std::fs::create_dir_all(&dir).unwrap();
    fake::install_app(&dir);

    let env_dump = tmp.path().join("env_dump.txt");
    let script = format!(
        r#"env > "{}"
printf '{{"type":"result","session_id":"s1","result":"done","is_error":false}}\n'
exit 0"#,
        env_dump.display()
    );
    let bin = fake_agent(tmp.path(), "app-engine", &script);
    crate::crew::engine::set_test_engine_bin(Some(&bin.to_string_lossy()));

    let client = daemon(&dir).await;
    let created = client
        .call(
            "crewmate_create",
            json!({"name": "AppMate", "role": "r", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap().to_string();
    let t = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = t["task"]["id"].as_str().unwrap().to_string();
    let task = wait_task_state(&client, &id, &task_id, "done", atlas_core::scaling::HANG).await;
    assert_eq!(task["state"], "done");

    let dump = std::fs::read_to_string(&env_dump).unwrap();
    let mut env: BTreeMap<String, String> = dump
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    // The task that dumped this environment has ended, and an ended task asks for no token: the helper's calls below are
    // made from a task that is running.
    let mut live = crate::crew::store::Task::new("test", "look");
    live.state = crate::crew::store::TaskState::Running;
    crate::crew::store::CrewStore::new(&dir)
        .append_task(&id, &live)
        .unwrap();
    let hub = super::fixture::hub_of(&dir).await;
    hub.crew.runners.test_set_running(&id, &live.id, true);
    env.insert("ATLAS_PANE_KEY".into(), format!("crew:{id}:{}", live.id));
    // The dumped token died with its task (`task_hooks`); the running task this stands for holds one of its own.
    env.insert(
        "ATLAS_HOOK_TOKEN".into(),
        hub.crew.task_hooks.issue(&id, &live.id).unwrap(),
    );
    assert_eq!(env["GIT_AUTHOR_NAME"], "atlas-crew-box[bot]");
    assert_eq!(env["GIT_COMMITTER_NAME"], "atlas-crew-box[bot]");
    assert_eq!(
        env["GIT_AUTHOR_EMAIL"],
        "4242+atlas-crew-box[bot]@users.noreply.github.com"
    );
    assert!(
        env["GIT_CONFIG_VALUE_2"].ends_with(" crew git-credential"),
        "{}",
        env["GIT_CONFIG_VALUE_2"]
    );
    // The hooks directory, written by hostd for the agent to read, holds the dispatcher.
    assert_eq!(env["GIT_CONFIG_KEY_4"], "core.hooksPath");
    assert!(
        std::fs::read_to_string(
            std::path::Path::new(&env["GIT_CONFIG_VALUE_4"]).join("commit-msg")
        )
        .unwrap()
        .contains("Co-authored-by")
    );
    // No token, no password, nothing that was ever minted, in anything the agent was started with.
    assert!(
        !dump.contains("ghs_"),
        "a token is in the agent's environment"
    );
    assert!(!dump.contains("x-access-token"));
    assert_eq!(
        mints.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "no token is made to start a task"
    );

    // git asks the helper: the helper asks hostd over the agent's own hook endpoint. The agent of the real task would still be
    // running while git asks; this one finished, so the task is put back to running (a token is only for a live task, #951).
    crate::crew::store::CrewStore::new(&dir)
        .update_task(&id, &task_id, |t| {
            t.state = crate::crew::store::TaskState::Running;
            Ok(())
        })
        .unwrap();
    let env_for_shim = env.clone();
    let lookup = move |k: &str| env.get(k).cloned();
    let (out, err) = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let mut err = Vec::new();
        helper::get(
            "protocol=https\nhost=github.com\npath=acme/web.git\n\n".as_bytes(),
            &mut out,
            &mut err,
            &lookup,
        )
        .unwrap();
        // A repo the app is not installed on: nothing is printed, and the reason is.
        let mut other = Vec::new();
        let mut other_err = Vec::new();
        helper::get(
            "protocol=https\nhost=github.com\npath=other/repo.git\n\n".as_bytes(),
            &mut other,
            &mut other_err,
            &lookup,
        )
        .unwrap();
        assert!(other.is_empty());
        assert!(
            String::from_utf8_lossy(&other_err).contains("not installed on other/repo"),
            "{}",
            String::from_utf8_lossy(&other_err)
        );
        (
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    })
    .await
    .unwrap();
    assert_eq!(
        out, "username=x-access-token\npassword=ghs_token_1\n",
        "{err}"
    );

    // `gh` in the agent: the shim first on its PATH, asking hostd for each call, the real `gh` getting the token alone.
    let path = env_for_shim["PATH"].clone();
    let shims = std::path::PathBuf::from(path.split(':').next().unwrap());
    assert!(shims.ends_with("shims"), "{path}");
    assert!(
        std::fs::symlink_metadata(shims.join("gh"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    // The real gh stands in as a script that calls the fake GitHub the way `gh api` does, with what it was given.
    let real = tmp.path().join("real-bin");
    std::fs::create_dir_all(&real).unwrap();
    let script = real.join("gh");
    std::fs::write(
        &script,
        "#!/bin/sh\nexec curl -sS -H \"Authorization: Bearer ${GH_TOKEN:-none}\" \"$GH_FAKE_API/$2\"\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let search = std::env::join_paths([shims.clone(), real.clone()]).unwrap();
    let (cwd, base) = (tmp.path().to_path_buf(), gh.base.clone());
    tokio::task::spawn_blocking(move || {
        let me = std::env::current_exe().unwrap();
        let lookup = |k: &str| env_for_shim.get(k).cloned();
        for endpoint in ["repos/acme/web/issues/5", "repos/other/repo/issues/1"] {
            let a = ["api".to_string(), endpoint.to_string()];
            let launch = crate::crew::gh_shim::plan(&a, &lookup, &cwd, &search, &me).unwrap();
            // Past the shim's own link, to the real gh.
            assert_eq!(launch.program, script);
            let mut c = std::process::Command::new(&launch.program);
            c.args(&launch.args)
                .env("GH_FAKE_API", &base)
                .env_remove("GH_TOKEN");
            if let Some(t) = &launch.token {
                c.env("GH_TOKEN", t);
            }
            let out = c.output().unwrap();
            assert!(out.status.success());
            // The shim and gh say nothing of the token: stderr is empty, and stdout is only GitHub's answer.
            assert!(
                out.stderr.is_empty(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(!String::from_utf8_lossy(&out.stdout).contains("ghs_"));
        }
    })
    .await
    .unwrap();
    let bearer = |path: &str| {
        gh.seen()
            .into_iter()
            .find(|r| r.path == path)
            .unwrap()
            .bearer
    };
    // The covered repo's call carried the installation token; the other one went out as gh would have (no token).
    assert_eq!(
        bearer("/repos/acme/web/issues/5").as_deref(),
        Some("ghs_token_1")
    );
    assert_eq!(
        bearer("/repos/other/repo/issues/1").as_deref(),
        Some("none")
    );
    // And still nothing of it in the environment hostd gave the agent, or on disk under hostd's directory.
    assert!(!dump.contains("ghs_"));
    fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            // The `gh` link of the shims directory is the test binary itself, which holds this very text.
            if std::fs::symlink_metadata(&p)
                .unwrap()
                .file_type()
                .is_symlink()
            {
                continue;
            }
            if p.is_dir() {
                walk(&p, out)
            } else {
                out.push(p)
            }
        }
    }
    let mut files = vec![];
    // Everything the test made: hostd's directory (its logs, the audit, every task record and transcript, the
    // crewmate's runtime files) and the agent's environment dump beside it.
    walk(tmp.path(), &mut files);
    assert!(files.iter().any(|f| f.ends_with("crew-audit.jsonl")));
    for f in files {
        let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap_or_default()).into_owned();
        assert!(!text.contains("ghs_token"), "{} holds a token", f.display());
    }
    // The task record as a client reads it, and the crew's audit as a client reads it.
    let record = client
        .call("crewmate_tasks", json!({"id": id, "limit": 5}))
        .await
        .unwrap();
    let audit_reply = client
        .call("crew_audit", json!({"limit": 100}))
        .await
        .unwrap();
    for reply in [record.to_string(), audit_reply.to_string()] {
        assert!(!reply.contains("ghs_"), "{reply}");
    }

    // The token was made for the one repo, and audited without being written.
    let mint = gh
        .seen()
        .into_iter()
        .find(|r| r.path == "/app/installations/7/access_tokens")
        .unwrap();
    assert_eq!(mint.body["repositories"], json!(["web"]));
    let audit = std::fs::read_to_string(dir.join("crew-audit.jsonl")).unwrap();
    assert!(
        audit.contains("github_token_minted") && audit.contains("acme/web"),
        "{audit}"
    );
    assert!(!audit.contains("ghs_"));
}

// Contract with both apps (`testdata/crew/crew_github_status.json`): what `crew_github_status` answers over the wire. What
// each connection can do comes from what `gh` and GitHub really say about the repositories the crewmates work on.
#[tokio::test(flavor = "multi_thread")]
async fn the_github_status_over_the_wire_and_its_fixture() {
    let _lock = lock_agent_bin().await;
    let (api, _) = fake_github().await;
    let _base = Base::set(&api.base);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    // `gh` as the server's: its scopes and what GitHub answers about a repository are files a case rewrites.
    let gh = fake_agent(
        tmp.path(),
        "gh",
        &format!(
            r#"cd "{}"
[ "$1" = --version ] && exit 0
if [ "$1" = auth ]; then
  [ -f scopes ] || exit 1
  echo '  ✓ Logged in to github.com account alice (keyring)'
  echo "  - Token scopes: $(cat scopes)"
  exit 0
fi
case "$(cat repo 2>/dev/null)" in
  readonly) echo '{{"permissions":{{"push":false}}}}' ;;
  org) echo 'gh: the `acme` organization has enabled OAuth App access restrictions (HTTP 403)' >&2; exit 1 ;;
  sso) echo 'gh: Resource protected by organization SAML enforcement. (HTTP 403)' >&2; exit 1 ;;
  gone) echo 'gh: Not Found (HTTP 404)' >&2; exit 1 ;;
  *) echo '{{"permissions":{{"push":true}}}}' ;;
esac"#,
            tmp.path().display()
        ),
    )
    .display()
    .to_string();
    let set = |file: &str, v: &str| std::fs::write(tmp.path().join(file), v).unwrap();
    let status = || async { client.call("crew_github_status", json!({})).await.unwrap() };
    let why = |v: &Value| -> Vec<String> {
        ["clone", "open_prs", "comment_prs", "ci_status"]
            .iter()
            .map(|c| v["can"][c]["why"].as_str().unwrap_or("ok").to_string())
            .collect()
    };

    *crate::crew::proc::TEST_GH_PROGRAM.lock() =
        Some(tmp.path().join("no-gh").display().to_string());
    let not_installed = status().await;
    *crate::crew::proc::TEST_GH_PROGRAM.lock() = Some(gh);
    let logged_out = status().await;
    assert_eq!(why(&logged_out), ["not_connected"; 4]);
    set("scopes", "'gist', 'read:org', 'repo', 'workflow'");
    let logged_in = status().await;
    assert_eq!(why(&logged_in), ["ok"; 4]);

    // A crewmate on a repository: from here each answer is about it.
    let mate = super::fixture::create_crewmate(&client, "Repo").await;
    let hub = super::fixture::hub_of(&dir).await;
    let project = |repo: &str| {
        let mut c = hub.crew.store.load_crewmate(&mate).unwrap();
        c.project = Some(crate::crew::store::ProjectRef::Git {
            url: format!("https://github.com/{repo}.git"),
            branch: None,
        });
        hub.crew.store.save_crewmate(&c).unwrap();
    };
    project("acme/web");

    set("scopes", "'gist', 'read:org'");
    let scope_missing = status().await;
    assert_eq!(why(&scope_missing), ["scope"; 4]);
    set("scopes", "'repo', 'read:org'");

    set("repo", "org");
    let org_approval = status().await;
    assert_eq!(why(&org_approval), ["org_approval"; 4]);
    assert_eq!(org_approval["can"]["clone"]["repo"], "acme/web");
    assert!(
        org_approval["can"]["clone"]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://github.com/settings/connections/applications/")
    );
    set("repo", "sso");
    assert_eq!(why(&status().await), ["sso"; 4]);
    set("repo", "gone");
    assert_eq!(why(&status().await), ["no_access"; 4]);
    set("repo", "readonly");
    let read_only = status().await;
    assert_eq!(why(&read_only), ["ok", "read_only", "ok", "ok"]);
    set("repo", "ok");

    // The app, with no `gh` login: all four where it is installed, its install page where it is not.
    std::fs::remove_file(tmp.path().join("scopes")).unwrap();
    fake::install_app(&dir);
    let app_connected = status().await;
    assert_eq!(why(&app_connected), ["ok"; 4]);
    assert_eq!(app_connected["app"], "atlas-crew-box");
    project("acme/other");
    let app_not_installed = status().await;
    assert_eq!(why(&app_not_installed), ["app_not_installed"; 4]);
    assert_eq!(
        app_not_installed["can"]["open_prs"]["url"],
        "https://github.com/apps/atlas-crew-box/installations/new"
    );
    *crate::crew::proc::TEST_GH_PROGRAM.lock() = None;

    super::contract::check(
        "crew_github_status.json",
        &json!({
            "logged_in": logged_in, "logged_out": logged_out, "not_installed": not_installed,
            "scope_missing": scope_missing, "org_approval": org_approval, "read_only": read_only,
            "app_connected": app_connected, "app_not_installed": app_not_installed,
        }),
    );
}

/// A `gh` signed in as `alice` that writes what it was run with, and gives a device code to `auth login`.
fn device_gh(dir: &std::path::Path) -> String {
    fake_agent(
        dir,
        "gh",
        &format!(
            r#"echo "$@" >> "{0}/gh.args"
case "$1 $2" in
  "auth login") echo '! First copy your one-time code: ABCD-1234' >&2 ;;
  "auth status") echo '  ✓ Logged in to github.com account alice (keyring)' ;;
  "api user") echo '{{"login":"alice","id":7,"name":"Alice A"}}' ;;
esac"#,
            dir.display()
        ),
    )
    .display()
    .to_string()
}

/// Points `gh` and `git config --global` at the test's own, for as long as it lives.
struct Server;

impl Server {
    fn set(gh: String, git_config: std::path::PathBuf) -> Self {
        *crate::crew::proc::TEST_GH_PROGRAM.lock() = Some(gh);
        *crate::crew::github::TEST_GIT_CONFIG_GLOBAL.lock() = Some(git_config);
        Self
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        *crate::crew::proc::TEST_GH_PROGRAM.lock() = None;
        *crate::crew::github::TEST_GIT_CONFIG_GLOBAL.lock() = None;
    }
}

// The device login is the one step: it leaves the server with
// a git identity, which a crewmate already working reads at its next commit.
#[tokio::test(flavor = "multi_thread")]
async fn the_device_login_asks_for_workflows_and_gives_the_server_a_git_identity() {
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("gitconfig");
    std::fs::write(&config, "").unwrap();
    let _server = Server::set(device_gh(tmp.path()), config.clone());
    let client = daemon(&tmp.path().join("hostd")).await;

    let flow = client
        .call("crew_github_login_start", json!({}))
        .await
        .unwrap();
    assert_eq!(flow["user_code"], "ABCD-1234");
    let ended = tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let p = client
                .call("crew_github_login_poll", json!({}))
                .await
                .unwrap();
            if p["state"] != "pending" {
                return p;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the login never ended");
    assert_eq!(ended, json!({"state": "done", "login": "alice"}));

    let args = std::fs::read_to_string(tmp.path().join("gh.args")).unwrap();
    // Changing workflows decides what runs with the CI secrets: not asked for unless chosen.
    assert!(!args.contains("workflow"), "{args}");
    client
        .call("crew_github_login_start", json!({"workflows": true}))
        .await
        .unwrap();
    let args = std::fs::read_to_string(tmp.path().join("gh.args")).unwrap();
    assert!(args.contains("--web --scopes workflow"), "{args}");
    let written = std::fs::read_to_string(&config).unwrap();
    assert!(written.contains("name = Alice A"), "{written}");
    assert!(
        written.contains("email = 7+alice@users.noreply.github.com"),
        "{written}"
    );
}

// A server logged in before this (no git identity) still commits, as the account; a server that has its own identity keeps it.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_commits_as_the_logged_in_account_only_when_the_server_has_no_identity() {
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("gitconfig");
    std::fs::write(&config, "").unwrap();
    let _server = Server::set(device_gh(tmp.path()), config.clone());
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = super::fixture::create_crewmate(&client, "Alone").await;
    let hub = super::fixture::hub_of(&dir).await;
    let env = || async {
        crate::crew::github::app::agent_env(&hub, &id, "crew:x:y")
            .await
            .into_iter()
            .collect::<BTreeMap<_, _>>()
    };

    let none = env().await;
    assert_eq!(none["GIT_AUTHOR_NAME"], "Alice A");
    assert_eq!(
        none["GIT_COMMITTER_EMAIL"],
        "7+alice@users.noreply.github.com"
    );

    std::fs::write(&config, "[user]\nname = Own\nemail = own@box\n").unwrap();
    assert!(!env().await.contains_key("GIT_AUTHOR_NAME"));
}

/// What git answers for a github.com password with `env`, and nothing of the machine's own configuration.
fn git_password(env: &[(String, String)], token: &str) -> String {
    use std::io::Write as _;
    let mut git = std::process::Command::new("git")
        .args(["credential", "fill"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .envs(env.iter().map(|(k, v)| (k, v)))
        .env("GITHUB_TOKEN", token)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    git.stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=github.com\n\n")
        .unwrap();
    String::from_utf8(git.wait_with_output().unwrap().stdout).unwrap()
}

// A crewmate with a `GITHUB_TOKEN` of its own and a server with no login at all: git takes the token from the environment
// (`gh` already does), the commits are its account's, and its task does not wait for a login.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmates_own_token_is_enough_for_git() {
    let _lock = lock_agent_bin().await;
    let fake = fake::serve(|r| match r.path.as_str() {
        "/user" if r.bearer.as_deref() == Some("ghp_own") => {
            (200, r#"{"login":"bot","id":9}"#.into())
        }
        _ => (404, "{}".into()),
    })
    .await;
    let _base = Base::set(&fake.base);
    let tmp = tempfile::tempdir().unwrap();
    let _server = Server::set(device_gh(tmp.path()), tmp.path().join("gitconfig"));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = super::fixture::create_crewmate(&client, "Own").await;
    let hub = super::fixture::hub_of(&dir).await;
    hub.crew
        .store
        .set_secret(&id, "GITHUB_TOKEN", "ghp_own")
        .unwrap();

    let env = crate::crew::github::app::agent_env(&hub, &id, "crew:x:y").await;

    let answer = git_password(&env, "ghp_own");
    assert!(answer.contains("password=ghp_own\n"), "{answer}");
    let env: BTreeMap<_, _> = env.into_iter().collect();
    assert_eq!(env["GIT_AUTHOR_EMAIL"], "9+bot@users.noreply.github.com");
    assert!(!env.values().any(|v| v.contains("ghp_own")), "{env:?}");
}

// The app alone, on a server with no isolation and no `gh` login: hostd's own clone and fetch use an installation token, so
// the task does not wait for a second connection.
#[tokio::test(flavor = "multi_thread")]
async fn with_only_the_app_hostds_checkout_authenticates_with_an_installation_token() {
    let _lock = lock_agent_bin().await;
    let (gh, _) = fake_github().await;
    let _base = Base::set(&gh.base);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    std::fs::create_dir_all(&dir).unwrap();
    fake::install_app(&dir);
    let client = daemon(&dir).await;
    let id = super::fixture::create_crewmate(&client, "Cloner").await;
    let hub = super::fixture::hub_of(&dir).await;
    let mut c = hub.crew.store.load_crewmate(&id).unwrap();
    c.project = Some(crate::crew::store::ProjectRef::Git {
        url: "https://github.com/acme/web.git".into(),
        branch: None,
    });
    hub.crew.store.save_crewmate(&c).unwrap();

    assert!(crate::crew::github::app::reaches_project(&hub, &id).await);
    let git =
        crate::crew::github::app::with_project_token(&hub, &id, crate::crew::gitrun::Git::local())
            .await;
    let out = git
        .run_net(
            Some(tmp.path()),
            &[
                "-c",
                "alias.ask=!printf 'protocol=https\\nhost=github.com\\n\\n' | git credential fill",
                "ask",
            ],
        )
        .await
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("password=ghs_token_1\n"), "{said}");
}

/// A hostd with one crewmate on `acme/web` that has its own `GITHUB_TOKEN`.
struct Own {
    tmp: tempfile::TempDir,
    client: crate::HostClient,
    hub: std::sync::Arc<crate::server::Hub>,
    id: String,
}

impl Own {
    async fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let client = daemon(&dir).await;
        let id = super::fixture::create_crewmate(&client, "Own").await;
        let hub = super::fixture::hub_of(&dir).await;
        let mut c = hub.crew.store.load_crewmate(&id).unwrap();
        c.project = Some(crate::crew::store::ProjectRef::Git {
            url: "https://github.com/acme/web.git".into(),
            branch: None,
        });
        hub.crew.store.save_crewmate(&c).unwrap();
        hub.crew
            .store
            .set_secret(&id, "GITHUB_TOKEN", "ghp_own")
            .unwrap();
        Self {
            tmp,
            client,
            hub,
            id,
        }
    }
}

// Every use of the crewmate's own token leaves a line, the checkout hostd runs itself (no isolation) too.
#[tokio::test(flavor = "multi_thread")]
async fn a_checkout_with_the_crewmates_own_token_is_audited() {
    let _lock = lock_agent_bin().await;
    let own = Own::new().await;

    let git = crate::crew::secrets::git_for_checkout(&own.hub, &own.id, own.tmp.path());

    assert!(git.has_own_token());
    let lines = own
        .client
        .call(
            "crewmate_audit",
            json!({"id": own.id, "kind": "secret_read", "limit": 20}),
        )
        .await
        .unwrap()
        .to_string();
    assert!(lines.contains("checkout"), "{lines}");
}

// A revoked token is not replaced by the server's login: the task says so and no git runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_token_fails_the_task_and_uses_no_other_login() {
    let _lock = lock_agent_bin().await;
    let own = Own::new().await;
    let _server = Server::set(device_gh(own.tmp.path()), own.tmp.path().join("gitconfig"));
    let ran = own.tmp.path().join("git.ran");
    let git = fake_agent(
        own.tmp.path(),
        "git-record",
        &format!("echo \"$@\" >> \"{}\"\nexit 1", ran.display()),
    );
    own.client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": own.id, "name": "GITHUB_TOKEN"}),
        )
        .await
        .unwrap();

    let env: BTreeMap<_, _> = crate::crew::github::app::agent_env(&own.hub, &own.id, "crew:x:y")
        .await
        .into_iter()
        .collect();
    *crate::crew::project::TEST_GIT_PROGRAM.lock() = Some(git.display().to_string());
    let t = own
        .client
        .call(
            "crewmate_task",
            json!({"id": own.id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = t["task"]["id"].as_str().unwrap().to_string();
    let task = wait_task_state(
        &own.client,
        &own.id,
        &task_id,
        "failed",
        atlas_core::scaling::HANG,
    )
    .await;
    *crate::crew::project::TEST_GIT_PROGRAM.lock() = None;

    assert!(
        task["error"].as_str().unwrap().contains("revoked"),
        "{task}"
    );
    assert!(!ran.exists(), "git ran with another login");
    assert!(!env.values().any(|v| v.contains("gh auth")), "{env:?}");
    assert!(env["GH_CONFIG_DIR"].ends_with("no-gh-login"), "{env:?}");
}

// GitHub refuses a workflow change the connection may not make: the task's result and the status say it.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_workflow_push_is_said_in_the_result_and_the_status() {
    let _lock = lock_agent_bin().await;
    let own = Own::new().await;
    let _server = Server::set(device_gh(own.tmp.path()), own.tmp.path().join("gitconfig"));
    let crewmate = own.hub.crew.store.load_crewmate(&own.id).unwrap();
    let mut task = crate::crew::store::Task::new("test", "fix CI");
    own.hub.crew.store.append_task(&own.id, &task).unwrap();
    own.hub.crew.tape.record_finished(
        &task.id,
        "Bash",
        &json!({"command": "git push origin HEAD"}),
        " ! [remote rejected] (refusing to allow an OAuth App to create or update workflow `.github/workflows/ci.yml` without `workflow` scope)",
        true,
    );

    crate::crew::runner::finish_task_for_test(
        &own.hub,
        &crewmate,
        &mut task,
        Ok("Done.".into()),
        vec![],
    );

    let result = task.result.unwrap();
    assert!(result.contains("workflow file"), "{result}");
    let status = own
        .client
        .call("crew_github_status", json!({}))
        .await
        .unwrap();
    assert_eq!(
        status["workflow_refused"],
        json!({"by": "login", "repo": "acme/web"})
    );
}

// Connected through the app only, on a server without `gh`: nothing that needs it is ticked.
#[tokio::test(flavor = "multi_thread")]
async fn without_gh_the_app_alone_does_not_claim_pull_requests_or_ci() {
    let _lock = lock_agent_bin().await;
    let (api, _) = fake_github().await;
    let _base = Base::set(&api.base);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    std::fs::create_dir_all(&dir).unwrap();
    fake::install_app(&dir);
    let _server = Server::set(
        tmp.path().join("no-gh").display().to_string(),
        tmp.path().join("gitconfig"),
    );
    let client = daemon(&dir).await;

    let status = client.call("crew_github_status", json!({})).await.unwrap();

    assert_eq!(status["can"]["clone"]["ok"], true);
    for c in ["open_prs", "comment_prs", "ci_status"] {
        assert_eq!(status["can"][c]["why"], "gh_missing", "{status}");
    }
}
