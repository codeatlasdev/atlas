//! The crew server's GitHub App (#643, #644): created from GitHub's manifest flow, its key kept by hostd alone, and
//! used to reach GitHub as `<slug>[bot]` with installation tokens instead of the `gh` user's login.
//!
//! | file       | what it owns                                                                          |
//! |------------|---------------------------------------------------------------------------------------|
//! | `manifest` | the manifest the desktop posts to GitHub: minimal permissions, `public: false`        |
//! | `record`   | `<crew dir>/github-app.json` (0600): the app's id, key and webhook secret             |
//! | `jwt`      | RS256 app JWT with `ring`                                                             |
//! | `tokens`   | per-repo installation token cache, refreshed five minutes before expiry (fake clock)  |
//! | `service`  | conversion, status, removal, installation lookup, token minting, audit                |
//! | `api`      | [`Routed`]: the `GithubApi` that picks the app or `gh` per repository                 |
//! | `helper`   | `atlas crew git-credential`: asks hostd for a token per git operation                 |
//! | `env`      | the git environment of a crewmate: helper, bot identity (no secret)                   |
//! | `http`     | the one HTTP door to api.github.com (a fake on loopback under test)                   |
//! | `webhook`  | `POST /github/webhook`'s parts: signature, replayed ids, hook state, hook config, redelivery |
//!
//! Wire contract: `docs/crew.md` ("GitHub App").

mod api;
pub(crate) mod env;
#[cfg(test)]
pub(crate) mod fake;
pub mod gh_shim;
pub mod helper;
#[cfg(unix)]
mod hooks;
pub(crate) mod http;
mod jwt;
mod manifest;
mod record;
mod service;
#[cfg(test)]
mod tests;
mod tokens;
pub(crate) mod webhook;

pub(crate) use tokens::REFRESH_MARGIN_SECS;

use std::sync::Arc;

use serde_json::{Value, json};

use crate::crew::pane;
use crate::protocol::{Failure, HostCmd};
use crate::server::Hub;

pub(crate) use api::Routed;
pub(crate) use record::{AppRecord, Identity};
// Only the Unix-only `crew::tests::github_app` reaches it from outside; on Windows it would be an unused import.
#[cfg(all(test, unix))]
pub(crate) use http::TEST_API_BASE;
pub(crate) use service::{
    AppService, CODE_EXPIRED, CONVERSION_FAILED, EXISTS, FORBIDDEN, NONE, TokenError,
};
// The samples of `protocol::tests::reply_errors_json_contract`: the functions hostd itself fails with.
#[cfg(test)]
pub(crate) use service::{code_expired, conversion_failed, exists, forbidden, none};

/// The username git sends with an installation token as its password.
const USERNAME: &str = "x-access-token";

/// `crew_github_app_*`. `origin` is who is on the connection: a phone never sets the app up (its scopes already
/// refuse these commands; this is the second lock).
pub(crate) async fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    if origin.starts_with("phone:") {
        return Err(service::forbidden().into());
    }
    let app = &hub.crew.github_app;
    // The public URL setting: the webhook the app is made with, and the one its status reports.
    let url = hub.crew.store.load_crew_settings().public_url;
    let out = match cmd {
        HostCmd::CrewGithubAppManifest {
            owner_kind,
            org,
            workflows,
            server_name,
        } => {
            let server = server_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(crate::server::hostname);
            app.manifest(
                &owner_kind,
                org.as_deref(),
                workflows,
                &server,
                url.as_deref(),
            )
        }
        HostCmd::CrewGithubAppConvert { code } => {
            let out = app.convert(&code, url.as_deref()).await;
            if out.is_ok() {
                ensure_gh().await;
                #[cfg(unix)]
                ensure_shim(
                    hub,
                    &std::env::current_exe().unwrap_or_else(|_| "atlas".into()),
                );
                // A task parked on the Connect GitHub card looks again.
                hub.crew.notify_github_connected();
            }
            out
        }
        HostCmd::CrewGithubAppStatus {} => app.status(url.as_deref()).await,
        HostCmd::CrewGithubAppRemove {} => app.remove().await,
        _ => return Err("not a GitHub App command".into()),
    };
    out.map_err(Failure::from)
}

/// Nor does the `gh` of a crewmate with a token of its own reach the server's login: an empty configuration, and a token in
/// the environment that is nobody's ([`gh_shim::NO_LOGIN`]), which wins over the system keyring.
fn sign_gh_out(hub: &Hub, env: &mut Vec<(String, String)>) {
    let none = hub.crew.dir.join("no-gh-login");
    env.push(("GH_CONFIG_DIR".into(), none.to_string_lossy().into_owned()));
    env.push(("GH_TOKEN".into(), gh_shim::NO_LOGIN.into()));
    env.push(("GITHUB_TOKEN".into(), gh_shim::NO_LOGIN.into()));
}

/// Crewmates open and comment pull requests with `gh`, which an app-only server may not have yet. Linux only: the
/// release the installer downloads is the Linux one.
pub(super) async fn ensure_gh() {
    if cfg!(all(target_os = "linux", not(test)))
        && let Some(home) = dirs::home_dir()
        && let Err(e) = super::cli::ensure_gh_installed(&home).await
    {
        // i18n-ignore: log
        eprintln!("atlas crew: cannot install gh: {e}");
    }
}

#[cfg(unix)]
fn ensure_shim(hub: &Hub, exe: &std::path::Path) {
    if let Err(e) = gh_shim::ensure_dir(&hub.crew.dir, exe) {
        // i18n-ignore: log
        eprintln!("atlas crew: cannot make the gh shim: {e}");
    }
}

/// `POST /crew/<id>/git_credential` of the hook server: the installation token git needs for one operation of
/// crewmate `crewmate_id`'s task. The route is open to the crewmate's own hook token only (`hook_auth`), and the
/// pane key must name one of its live tasks.
pub(crate) async fn credential_reply(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let refuse = |status: &'static str, why: String| (status, json!({ "error": why }).to_string());
    let pane_key = v["pane_key"].as_str().unwrap_or_default();
    let task = match crate::crew::secrets::live_task(hub, crewmate_id, pane_key) {
        Ok(t) => t,
        Err(c) => {
            crate::crew::secrets::deny_line(hub, crewmate_id, None, "git_credential", &c);
            return crate::crew::secrets::route::refusal(&c);
        }
    };
    if !v["host"]
        .as_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("github.com"))
    {
        return refuse(
            "422 Unprocessable Entity",
            "git_credential: only github.com".into(),
        );
    }
    // A crewmate with a `GITHUB_TOKEN` of its own keeps it over the app, as a lease like any other (a revoked one is
    // refused, never replaced by the app's).
    if !matches!(
        hub.crew.store.lookup_secret(crewmate_id, "GITHUB_TOKEN"),
        crate::crew::store::secrets::Lookup::Unknown
    ) {
        return match crate::crew::secrets::issue(
            hub,
            crewmate_id,
            pane_key,
            "GITHUB_TOKEN",
            crate::crew::secrets::Via::Helper,
        )
        .await
        {
            Ok(t) => (
                "200 OK",
                json!({"username": USERNAME, "password": t.value, "expires_at": t.expires_at})
                    .to_string(),
            ),
            // `issue` wrote the refusal's line already.
            Err(c) => crate::crew::secrets::route::refusal(&c),
        };
    }
    // The repo git is talking to; without a path (an old git, a URL with none) the crewmate's own project.
    let repo = v["path"]
        .as_str()
        .and_then(helper::repo_of_path)
        .or_else(|| project_repo(hub, crewmate_id));
    let Some(repo) = repo else {
        return refuse(
            "422 Unprocessable Entity",
            "git_credential: no repository to make a token for".into(),
        );
    };
    // Every crewmate asks here, app or not (it may be connected while the task runs): none set up is not a refusal to audit.
    if matches!(hub.crew.github_app.record(), Ok(None)) {
        return refuse(
            "404 Not Found",
            "no GitHub App is set up on this server".into(),
        );
    }
    // A lease like any other secret: decided by the policy, audited with its task, scrubbed in every output.
    match crate::crew::secrets::issue_github(
        hub,
        crewmate_id,
        pane_key,
        &task,
        &repo,
        crate::crew::secrets::Via::Helper,
    )
    .await
    {
        Ok(t) => (
            "200 OK",
            json!({"username": USERNAME, "password": t.value, "expires_at": t.expires_at})
                .to_string(),
        ),
        Err(c) => {
            // As a read through `secrets::issue`: the owner finds a refused token (a rule on `github:<repo>`, the app down) in
            // the audit.
            crate::crew::secrets::deny_line(
                hub,
                crewmate_id,
                Some(&task),
                &format!("github:{repo}"),
                &c,
            );
            crate::crew::secrets::route::refusal(&c)
        }
    }
}

/// `owner/repo` of the crewmate's Git project.
pub(crate) fn project_repo(hub: &Hub, crewmate_id: &str) -> Option<String> {
    let mate = hub.crew.store.load_crewmate(crewmate_id).ok()?;
    match mate.project? {
        crate::crew::store::ProjectRef::Git { url, .. } => {
            crate::crew::project::parse_github_repo(&url)
        }
        crate::crew::store::ProjectRef::Path { .. } => None,
    }
}

/// Whether crewmate `id` works through the app: one is set up, and the crewmate has no `GITHUB_TOKEN` of its own.
pub(crate) fn uses_app(hub: &Hub, id: &str) -> bool {
    matches!(hub.crew.github_app.record(), Ok(Some(_)))
        && matches!(
            hub.crew.store.lookup_secret(id, "GITHUB_TOKEN"),
            crate::crew::store::secrets::Lookup::Unknown
        )
}

/// The environment of crewmate `id`'s agent for git and `gh`. Never a token: the git credential helper and the `gh`
/// shim ask hostd per operation.
///
/// - with an app: the helper, the bot identity, the hooks directory (`hooks`), and `ATLAS_CO_AUTHOR` for the person who
///   started the task (`pane_key` names it), whom the `commit-msg` hook credits;
/// - without one: the helper still, after git's own, so an app connected while the task runs is used at once; and, on a
///   server whose git has no identity, the account of the `gh` login;
/// - a crewmate with a `GITHUB_TOKEN` of its own keeps it, and commits as that account;
/// - `PATH` with the `gh` shim first, for a crewmate that is not its own Linux user. For one that is, the spawn helper
///   pins `PATH` and the installer links the shim into its engine directory.
pub(crate) async fn agent_env(hub: &Hub, id: &str, pane_key: &str) -> Vec<(String, String)> {
    use crate::crew::store::secrets::{Delivery, Lookup};
    // A dry run reaches no GitHub and runs no `git` or `gh`.
    let ask = hub.crew.dry_run().is_none();
    let isolated = hub.crew.store.isolated(id).is_some();
    // Its own token, in the environment: `gh` reads it there, and git is told to. Leased (or revoked): the helper and
    // the shim ask hostd, which answers from the crewmate's own secret.
    let (own, in_env) = match hub.crew.store.lookup_secret(id, "GITHUB_TOKEN") {
        Lookup::Found(f) => (true, f.delivery == Delivery::Env),
        Lookup::Revoked => (true, false),
        Lookup::Unknown => (false, false),
    };
    let own_identity = async || {
        let token = crate::crew::secrets::github_token_for_identity(hub, id)?;
        super::missing_identity(Some(&token)).await
    };
    if in_env {
        let who = if ask { own_identity().await } else { None };
        return env::own_token_env(who.as_ref());
    }
    let bot = hub.crew.github_app.identity().await;
    let app = bot.is_some();
    let who = if own {
        if ask { own_identity().await } else { None }
    } else if app {
        if ask {
            ensure_gh().await;
        }
        bot
    } else if ask && !isolated {
        super::missing_identity(None).await
    } else {
        None
    };
    let exe = std::env::current_exe().unwrap_or_else(|_| "atlas".into());
    let isolated = hub.crew.store.isolated(id).is_some();
    // Where the agent reads what hostd writes for it: `crew-runtime/` when isolated.
    #[cfg(unix)]
    let hooks = if !app && !own {
        None
    } else {
        let runtime = match hub.crew.store.isolated(id) {
            Some(iso) => iso.runtime(),
            None => hub.crew.store.crewmate_dir(id),
        };
        match hooks::ensure(&runtime) {
            Ok(d) => Some(d.to_string_lossy().into_owned()),
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: crewmate {id}: cannot write the git hooks: {e}");
                None
            }
        }
    };
    #[cfg(not(unix))]
    let hooks: Option<String> = None;
    let task = pane::task_id(pane_key, id).and_then(|t| hub.crew.store.task(id, t));
    let co_author = task.as_ref().and_then(|task| {
        // The person a GitHub event set the task off for, then every member who steered it and linked a GitHub account.
        let requester = task
            .origin
            .as_ref()
            .and_then(|o| o.requester.as_ref())
            .map(|u| env::co_author(&u.login, u.id));
        let credit = crate::crew::members::credit(hub, task);
        crate::crew::members::note_missing(hub, id, task, &credit);
        env::co_authors(requester.into_iter().chain(credit.trailers))
    });
    // A crewmate that is its own Linux user never gets the crew user's `gh` login as a fallback.
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut out = if app || own {
        env::git_env(
            &exe.to_string_lossy(),
            who.as_ref(),
            // A crewmate with a token of its own, revoked or refused, never gets the server's login instead.
            !isolated && !own,
            hooks.as_deref(),
            co_author.as_deref(),
        )
    } else {
        env::later_app_env(&exe.to_string_lossy(), who.as_ref())
    };
    if own && !isolated {
        sign_gh_out(hub, &mut out);
    }
    // The directory is on `PATH` with or without an app; `gh` appears in it once there is one, so an agent already
    // running finds it at its next command.
    #[cfg(unix)]
    if !isolated {
        if app || own {
            ensure_shim(hub, &exe);
        }
        let old = std::env::var_os("PATH").unwrap_or_default();
        let paths = std::iter::once(gh_shim::dir(&hub.crew.dir)).chain(std::env::split_paths(&old));
        if let Ok(path) = std::env::join_paths(paths) {
            out.push(("PATH".to_string(), path.to_string_lossy().into_owned()));
        }
    }
    out
}

/// What a task is told about commits when an app is set up: the identity is already in the environment, and the
/// `Co-authored-by:` trailer of the requester is added by the `commit-msg` hook (`hooks`).
pub(crate) fn commit_note(missing: &[String]) -> String {
    let mut note = "Commit with the git identity already configured (the GitHub App's bot); never change it. \
     A hook adds the Co-authored-by trailer of each person who asked or steered the task: do not write it yourself.\n"
        .to_string();
    if !missing.is_empty() {
        note.push_str(&format!(
            "{} steered this task but has no GitHub account linked, so no trailer is added for them: do not add one.\n",
            missing.join(", ")
        ));
    }
    note
}

/// Whether crewmate `id`'s project is reached through the app, with nothing from the `gh` login: an installation
/// covers its repo. Such a task does not wait for a `gh` login.
pub(crate) async fn reaches_project(hub: &Hub, id: &str) -> bool {
    if hub.crew.store.isolated(id).is_none() && !uses_app(hub, id) {
        return false;
    }
    match project_repo(hub, id) {
        Some(repo) => hub.crew.github_app.covers(&repo).await,
        None => false,
    }
}

/// `git` with an installation token for the crewmate's project repo, for the commands that talk to the network
/// (clone, fetch). The token lives only in that one git process's environment and expires within the hour; the
/// crewmate's agent never receives it. A crewmate with a token of its own, or a repo no installation covers, keeps
/// what it had (its own token, hostd's mirror, or the server's `gh` login).
pub(crate) async fn with_project_token(
    hub: &Hub,
    id: &str,
    git: crate::crew::gitrun::Git,
) -> crate::crew::gitrun::Git {
    if git.has_own_token() || !uses_app(hub, id) {
        return git;
    }
    let Some(repo) = project_repo(hub, id) else {
        return git;
    };
    match hub.crew.github_app.token_for(&repo).await {
        Ok(t) => git.with_token(Some(t.value)),
        Err(_) => git,
    }
}

/// A checkout made from hostd's mirror (before the app) reads and pushes through that mirror: with an installation
/// token the crewmate talks to the project itself, so `origin` is put back on the real URL, push URL included.
/// Nothing happens for a crewmate that does not get an app token, or whose checkout is not there yet (the clone
/// already used the real URL).
pub(crate) async fn use_project_origin(
    hub: &Hub,
    id: &str,
    git: &crate::crew::gitrun::Git,
    work_dir: &std::path::Path,
) {
    let own = !matches!(
        hub.crew.store.lookup_secret(id, "GITHUB_TOKEN"),
        crate::crew::store::secrets::Lookup::Unknown
    );
    if own || !git.has_own_token() {
        return;
    }
    let Some(repo) = project_repo(hub, id) else {
        return;
    };
    let url = format!("https://github.com/{repo}.git");
    for args in [
        vec!["remote", "set-url", "origin", url.as_str()],
        vec!["config", "--unset", "remote.origin.pushurl"],
    ] {
        let _ = git.run(Some(work_dir), &args).await;
    }
}
