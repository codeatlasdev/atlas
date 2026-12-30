//! A crewmate with a `GITHUB_TOKEN` of its own (audited, never replaced by another login), a refused workflow push, and
//! what the status may not claim.

use super::*;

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
        let id = crate::crew::tests::fixture::create_crewmate(&client, "Own").await;
        let hub = crate::crew::tests::fixture::hub_of(&dir).await;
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

// What `gh` and git of a crewmate with a revoked token get, on a machine whose keyring holds the person's login. `gh`
// reads an empty token as none and goes on to the keyring (cli/cli `AuthConfig.ActiveToken`); this one does the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_token_never_leaves_gh_or_git_with_the_keyrings_login() {
    let _lock = lock_agent_bin().await;
    let own = Own::new().await;
    own.client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": own.id, "name": "GITHUB_TOKEN"}),
        )
        .await
        .unwrap();
    let mut env: BTreeMap<String, String> =
        crate::crew::github::app::agent_env(&own.hub, &own.id, "crew:x:y")
            .await
            .into_iter()
            .collect();

    let gh = fake_agent(
        own.tmp.path(),
        "gh-with-keyring",
        "t=${GH_TOKEN:-$GITHUB_TOKEN}\n[ -n \"$t\" ] || t=KEYRING-LOGIN\necho \"$t\"",
    );
    let out = std::process::Command::new(gh).envs(&env).output().unwrap();
    let given = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        given.trim(),
        crate::crew::github::app::gh_shim::NO_LOGIN,
        "{env:?}"
    );

    // git: a keychain helper in the machine's configuration is reset, only the crew's own is asked.
    let config = own.tmp.path().join("keychain.gitconfig");
    std::fs::write(
        &config,
        "[credential]\n\thelper = \"!f() { echo username=me; echo password=KEYCHAIN-LOGIN; }; f\"\n",
    )
    .unwrap();
    // The crew's helper is this test binary here: a silent one stands for it, with nothing to answer.
    for v in env.values_mut() {
        if v.ends_with(" crew git-credential") {
            *v = "!true".into();
        }
    }
    let mut git = std::process::Command::new("git")
        .args(["credential", "fill"])
        .env("GIT_CONFIG_GLOBAL", &config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_ASKPASS")
        .envs(&env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::io::Write::write_all(
        &mut git.stdin.take().unwrap(),
        b"protocol=https\nhost=github.com\n\n",
    )
    .unwrap();
    let said = String::from_utf8(git.wait_with_output().unwrap().stdout).unwrap();
    assert!(!said.contains("KEYCHAIN-LOGIN"), "{said}");
}
