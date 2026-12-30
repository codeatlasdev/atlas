//! GitHub for a crew server: is `gh` there and signed in, the device-flow login the apps drive
//! (start, poll, logout) and waking tasks that wait for the connection. `cli` has the `gh` helpers; `app` is the
//! GitHub App of the server (manifest, key, installation tokens, the git credential helper).

mod api;
pub mod app;
pub(crate) mod checks;
mod cli;
pub(crate) mod reply;
pub(crate) mod status;
pub(crate) mod workflows;
pub(crate) use api::{Call, GhCli, GithubApi, PullRequest};
pub(crate) use reply::REPLY_MARKER;

/// Test-only: the API every `CrewHub::github()` returns. Process-wide, so a test that sets it holds
/// the agent-bin lock (`tests::fixture::lock_agent_bin`) for its whole run.
#[cfg(test)]
pub(crate) static TEST_GITHUB_API: parking_lot::Mutex<Option<Arc<dyn GithubApi>>> =
    parking_lot::Mutex::new(None);

use atlas_core::sys::CommandExt as _;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::server::Hub;
use cli::{ensure_gh_installed, gh_auth_setup_git, parse_gh_login, wait_for_gh_code};

/// In-progress `gh auth login` flow.
#[allow(dead_code)] // fields read via json! macro in handlers
pub(crate) struct GithubLoginHandle {
    pub user_code: String,
    pub verification_uri: String,
    /// Shared state updated by the background waiter.
    pub state: Arc<parking_lot::Mutex<GithubLoginState>>,
    /// Dropping the handle (a new login, a cancel, a logout) drops this and the waiter kills the `gh` child, so an
    /// abandoned login does not stay waiting for a browser nobody will open.
    _cancel: tokio::sync::oneshot::Sender<()>,
}

#[derive(Debug, Clone)]
pub(crate) enum GithubLoginState {
    Pending,
    Done,
    Error(String),
}

/// The text of `gh auth status` for github.com (it prints to stderr and stdout), `None` when gh
/// says it is not logged in.
async fn auth_status_text() -> Result<Option<String>, String> {
    let out = crate::crew::proc::gh_output(
        &["auth", "status", "--hostname", "github.com"],
        "gh auth status",
    )
    .await?;
    let text =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    Ok(out.status.success().then_some(text))
}

/// Test-only: the `GIT_CONFIG_GLOBAL` of every `git config --global` here, so a test never writes the developer's.
#[cfg(test)]
pub(crate) static TEST_GIT_CONFIG_GLOBAL: parking_lot::Mutex<Option<std::path::PathBuf>> =
    parking_lot::Mutex::new(None);

/// `git config --global <args>` of the crew user, whether it succeeded.
async fn git_global(args: &[&str]) -> bool {
    let mut cmd = tokio::process::Command::new("git");
    cmd.no_window().args(["config", "--global"]).args(args);
    #[cfg(test)]
    if let Some(file) = TEST_GIT_CONFIG_GLOBAL.lock().clone() {
        cmd.env("GIT_CONFIG_GLOBAL", file);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success())
}

/// Who the commits are when the server has no git identity of its own: the GitHub account of `token` (a crewmate's
/// own), else of the `gh` login. `None` when git already has one (it is left alone) or nobody can be asked.
pub(crate) async fn missing_identity(token: Option<&str>) -> Option<app::Identity> {
    if git_global(&["--get", "user.email"]).await {
        return None;
    }
    let user: Value = match token {
        Some(token) => app::http::Http::default()
            .json(
                reqwest::Method::GET,
                "user",
                app::http::Auth::Token(token),
                None,
            )
            .await
            .ok()?,
        None => {
            let out = crate::crew::proc::gh_output(&["api", "user"], "gh api user")
                .await
                .ok()?;
            serde_json::from_slice(&out.stdout).ok()?
        }
    };
    let (login, id) = (user["login"].as_str()?, user["id"].as_u64()?);
    Some(app::Identity {
        name: user["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .unwrap_or(login)
            .to_string(),
        email: format!("{id}+{login}@users.noreply.github.com"),
    })
}

/// `CrewGithubLoginStart`
pub(super) async fn login_start(hub: &Hub, workflows: bool) -> Result<Value, String> {
    let home = dirs::home_dir().ok_or("no home dir")?;
    ensure_gh_installed(&home).await?;
    {
        let mut g = hub.crew.github_login.lock().await;
        *g = None;
    }
    // Interactive and long by design (the user completes it in a browser): not bounded, but started
    // through the one `gh` constructor.
    let mut login = crate::crew::proc::gh_command();
    login.args([
        "auth",
        "login",
        "--hostname",
        "github.com",
        "--git-protocol",
        "https",
        "--web",
    ]);
    // A choice, as `workflows` is for the app: on top of gh's `repo`, `read:org` and `gist`, it lets a push change
    // `.github/workflows`, which decides what runs with the repository's CI secrets.
    if workflows {
        login.args(["--scopes", "workflow"]);
    }
    let mut child = login
        .env("BROWSER", "false")
        .env("GH_BROWSER", "false")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn gh: {e}"))?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (user_code, verification_uri) =
        wait_for_gh_code(stdout, stderr, std::time::Duration::from_secs(30))
            .await
            .ok_or("gh auth login did not produce a device code within 30s")?;
    let state = Arc::new(parking_lot::Mutex::new(GithubLoginState::Pending));
    let state2 = Arc::clone(&state);
    let (cancel, cancelled) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let result = tokio::select! {
            r = child.wait() => r,
            _ = cancelled => {
                let _ = child.kill().await;
                return;
            }
        };
        let mut s = state2.lock();
        if matches!(*s, GithubLoginState::Pending) {
            match result {
                Ok(status) if status.success() => *s = GithubLoginState::Done,
                Ok(status) => {
                    *s = GithubLoginState::Error(format!("gh auth login exited with {status}"))
                }
                Err(e) => *s = GithubLoginState::Error(format!("wait: {e}")),
            }
        }
    });
    let mut g = hub.crew.github_login.lock().await;
    *g = Some(GithubLoginHandle {
        user_code: user_code.clone(),
        verification_uri: verification_uri.clone(),
        state,
        _cancel: cancel,
    });
    Ok(json!({"user_code": user_code, "verification_uri": verification_uri}))
}

/// `CrewGithubLoginPoll`
pub(super) async fn login_poll(hub: &Hub) -> Result<Value, String> {
    let g = hub.crew.github_login.lock().await;
    let Some(handle) = g.as_ref() else {
        return Ok(json!({"state": "error", "error": "no login in progress"}));
    };
    let current = handle.state.lock().clone();
    match current {
        GithubLoginState::Pending => Ok(json!({"state": "pending"})),
        GithubLoginState::Error(e) => Ok(json!({"state": "error", "error": e})),
        GithubLoginState::Done => {
            drop(g);
            gh_auth_setup_git().await?;
            git_global(&["url.https://github.com/.insteadOf", "git@github.com:"]).await;
            // In the server's git config, not an environment: a crewmate already working commits with it too.
            if let Some(who) = missing_identity(None).await {
                git_global(&["user.name", &who.name]).await;
                git_global(&["user.email", &who.email]).await;
            }
            let text = auth_status_text().await?.unwrap_or_default();
            let login = parse_gh_login(&text);
            let mut g2 = hub.crew.github_login.lock().await;
            *g2 = None;
            hub.crew.notify_github_connected();
            Ok(json!({"state": "done", "login": login}))
        }
    }
}

/// `CrewGithubLoginCancel`: stop the login in progress (its `gh` child is killed); none in progress is not an error.
pub(super) async fn login_cancel(hub: &Hub) -> Result<Value, String> {
    *hub.crew.github_login.lock().await = None;
    Ok(json!({}))
}

/// `CrewGithubLogout`
pub(super) async fn logout(hub: &Hub) -> Result<Value, String> {
    // On a person's own computer the sign-in is theirs, not the crew's: signing it out would sign the person out.
    if !hub.crew_host {
        return Err("on your own computer the crew uses your GitHub sign-in: sign out with `gh auth logout`".into());
    }
    {
        let mut g = hub.crew.github_login.lock().await;
        *g = None;
    }
    let _ = crate::crew::proc::gh_output(
        &["auth", "logout", "--hostname", "github.com"],
        "gh auth logout",
    )
    .await;
    git_global(&["--unset", "credential.https://github.com.helper"]).await;
    git_global(&["--unset", "url.https://github.com/.insteadOf"]).await;
    Ok(json!({}))
}

/// `CrewGithubConnectResume`
pub(super) fn connect_resume(hub: &Hub) -> Result<Value, String> {
    // Always fire the notification; the waiting runner calls is_github_logged_in()
    // after waking and returns Connected only if truly logged in. This also lets
    // tests drive the check via TEST_GITHUB_LOGGED_IN without spawning gh.
    hub.crew.notify_github_connected();
    Ok(json!({}))
}
