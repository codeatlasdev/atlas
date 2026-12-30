//! `crew_github_status`: what this server's one GitHub connection can really do, for each of the four things the
//! screen promises (clone private repositories, open pull requests, comment on them, read CI), and when it cannot, why.
//!
//! The answer is per server and is checked against the repositories the server's crewmates work on: an organisation
//! that has not approved the login, a repository the app is not installed on or a read-only account only show there.

use serde_json::{Map, Value, json};

use super::app::{AppRecord, TokenError};
use crate::server::Hub;

/// The four things, in the order the screen shows them.
const CAPABILITIES: [&str; 4] = ["clone", "open_prs", "comment_prs", "ci_status"];
const OPEN: usize = 1;
const COMMENT: usize = 2;
const CI: usize = 3;
/// The most repositories one status asks GitHub about.
const MAX_REPOS: usize = 20;
/// Where a person asks an organisation to approve GitHub CLI (its OAuth app id is public), or authorizes it for SSO.
const CLI_GRANT: &str = "https://github.com/settings/connections/applications/178c6fc778ccc68e1d6a";

#[derive(Clone, Debug, Default)]
struct Problem {
    why: &'static str,
    repo: Option<String>,
    url: Option<String>,
}

type Can = [Option<Problem>; 4];

fn all(why: &'static str, repo: Option<&str>, url: Option<String>) -> Can {
    std::array::from_fn(|_| {
        Some(Problem {
            why,
            repo: repo.map(str::to_string),
            url: url.clone(),
        })
    })
}

const GH_INSTALL: &str = "https://github.com/cli/cli#installation";

/// The scopes of `gh auth status` (`Token scopes: 'gist', 'repo'`), `None` when gh prints none (a fine-grained or
/// environment token: only the repositories themselves can tell).
pub(super) fn parse_scopes(text: &str) -> Option<Vec<String>> {
    let line = text.lines().find_map(|l| l.split_once("Token scopes:"))?.1;
    Some(
        line.split(',')
            .map(|s| s.trim().trim_matches(['\'', '"']).to_string())
            .filter(|s| !s.is_empty() && s != "none")
            .collect(),
    )
}

/// The login half: what is known about the `gh` user of the server.
struct Cli {
    scopes: Option<Vec<String>>,
    /// Crewmates run as their own users and never get this login (`mirror`): they only clone with it.
    isolated: bool,
}

impl Cli {
    /// What the login can do with `repo` (`None`: no repository to try it on yet).
    async fn judge(&self, repo: Option<&str>) -> Can {
        let mut can = Can::default();
        if self
            .scopes
            .as_ref()
            .is_some_and(|s| !s.iter().any(|s| s == "repo"))
        {
            return all("scope", None, None);
        }
        if let Some(repo) = repo {
            match probe(repo).await {
                Ok(true) => {}
                Ok(false) => {
                    can[OPEN] = Some(Problem {
                        why: "read_only",
                        repo: Some(repo.to_string()),
                        url: Some(format!("https://github.com/{repo}")),
                    });
                }
                Err((why, url)) => return all(why, Some(repo), url),
            }
        }
        if self.isolated {
            for i in [OPEN, COMMENT, CI] {
                can[i] = Some(Problem {
                    why: "isolated",
                    ..Problem::default()
                });
            }
        }
        can
    }
}

/// Whether the login may push to `repo`, or why it cannot reach it (and where to fix that).
async fn probe(repo: &str) -> Result<bool, (&'static str, Option<String>)> {
    let out = crate::crew::proc::gh_output(&["api", &format!("repos/{repo}")], "gh api")
        .await
        .map_err(|_| ("unreachable", None))?;
    if out.status.success() {
        let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| ("unreachable", None))?;
        return Ok(v["permissions"]["push"].as_bool().unwrap_or(true));
    }
    // GitHub's own words for each refusal; `gh` prints them.
    let said = String::from_utf8_lossy(&out.stderr);
    Err(if said.contains("OAuth App access restrictions") {
        ("org_approval", Some(CLI_GRANT.to_string()))
    } else if said.contains("SAML") {
        ("sso", Some(CLI_GRANT.to_string()))
    } else if said.contains("HTTP 404") {
        ("no_access", Some(format!("https://github.com/{repo}")))
    } else if said.contains("HTTP 401") {
        ("scope", None)
    } else {
        ("unreachable", None)
    })
}

/// What the app's own permissions allow (an app made by hand, or before one was asked for, may lack some).
fn judge_app(permissions: &Value, url: &str) -> Can {
    let has = |k: &str, write: bool| {
        !permissions.is_object()
            || permissions[k]
                .as_str()
                .is_some_and(|v| !write || v == "write")
    };
    let ok = [
        has("contents", false),
        has("contents", true) && has("pull_requests", true),
        has("pull_requests", true) || has("issues", true),
        has("checks", false) && has("actions", false),
    ];
    std::array::from_fn(|i| {
        (!ok[i]).then(|| Problem {
            why: "app_permission",
            repo: None,
            url: Some(url.to_string()),
        })
    })
}

/// The `owner/name` of every GitHub project a crewmate of this server works on.
fn repos(hub: &Hub) -> Vec<String> {
    let mut all: Vec<String> = hub
        .crew
        .store
        .list_crewmates()
        .iter()
        .filter_map(|c| super::app::project_repo(hub, &c.id))
        .collect();
    all.sort();
    all.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    all.truncate(MAX_REPOS);
    all
}

/// The first problem of each capability wins: one broken repository is enough to say so.
fn merge(into: &mut Can, from: Can) {
    for (a, b) in into.iter_mut().zip(from) {
        if a.is_none() {
            *a = b;
        }
    }
}

/// What the server's app and login together let its crewmates do, over the repositories they work on.
async fn connection(hub: &Hub, app: Option<&AppRecord>, cli: Option<&Cli>) -> Result<Can, String> {
    // The login serves a crewmate only when it can be handed to it.
    let cli_reaches = cli.is_some_and(|c| !c.isolated);
    let install_url = app
        .as_ref()
        .map(|a| format!("https://github.com/apps/{}/installations/new", a.slug));
    let repos = repos(hub);
    let mut can = Can::default();
    match (app, &install_url) {
        (Some(rec), Some(url)) => {
            for repo in &repos {
                let one = match hub.crew.github_app.token_for(repo).await {
                    Ok(_) => judge_app(&rec.permissions, url),
                    Err(TokenError::NotCovered(_)) if cli_reaches => match cli {
                        Some(c) => c.judge(Some(repo)).await,
                        None => Can::default(),
                    },
                    Err(TokenError::NotCovered(_)) => {
                        all("app_not_installed", Some(repo), Some(url.clone()))
                    }
                    Err(_) => all("unreachable", Some(repo), None),
                };
                merge(&mut can, one);
            }
            if repos.is_empty() && !cli_reaches {
                let app_status = hub
                    .crew
                    .github_app
                    .status(None)
                    .await
                    .map_err(|e| e.message)?;
                let none = app_status["app"]["installations"]
                    .as_array()
                    .is_none_or(Vec::is_empty);
                can = if app_status["app"]["installations_error"].is_string() {
                    all("unreachable", None, None)
                } else if none {
                    all("app_not_installed", None, Some(url.clone()))
                } else {
                    judge_app(&rec.permissions, url)
                };
            }
        }
        _ => match cli {
            Some(c) if repos.is_empty() => can = c.judge(None).await,
            Some(c) => {
                for repo in &repos {
                    merge(&mut can, c.judge(Some(repo)).await);
                }
            }
            None => can = all("not_connected", None, None),
        },
    }
    Ok(can)
}

async fn gh_installed() -> bool {
    crate::crew::proc::gh_output(&["--version"], "gh --version")
        .await
        .is_ok_and(|o| o.status.success())
}

/// `CrewGithubStatus`
pub(crate) async fn status(hub: &Hub) -> Result<Value, String> {
    let has_app = hub.crew.github_app.record()?.is_some();
    let mut installed = gh_installed().await;
    // Crewmates open and comment pull requests with `gh`: a server connected through the app only gets it here too.
    if !installed && has_app {
        super::app::ensure_gh().await;
        installed = gh_installed().await;
    }
    let text = if installed {
        super::auth_status_text().await?
    } else {
        None
    };
    let login = text.as_deref().and_then(super::cli::parse_gh_login);
    let app = hub.crew.github_app.record()?;
    let cli = login.is_some().then(|| Cli {
        scopes: text.as_deref().and_then(parse_scopes),
        isolated: hub.crew.store.isolation().is_some(),
    });
    let mut can = connection(hub, app.as_ref(), cli.as_ref()).await?;
    if !installed && app.is_some() {
        for i in [OPEN, COMMENT, CI] {
            can[i] = Some(Problem {
                why: "gh_missing",
                repo: None,
                url: Some(GH_INSTALL.to_string()),
            });
        }
    }
    let can: Map<String, Value> = CAPABILITIES
        .iter()
        .zip(can)
        .map(|(name, problem)| {
            let value = match problem {
                None => json!({"ok": true}),
                Some(p) => {
                    let mut v = json!({"ok": false, "why": p.why});
                    if let Some(r) = p.repo {
                        v["repo"] = json!(r);
                    }
                    if let Some(u) = p.url {
                        v["url"] = json!(u);
                    }
                    v
                }
            };
            (name.to_string(), value)
        })
        .collect();
    let workflow_refused = super::workflows::still_refused(
        hub,
        text.as_deref().and_then(parse_scopes).as_deref(),
        login.is_some(),
        app.as_ref().map(|a| &a.permissions),
    );
    let mut reply = json!({
        "installed": installed,
        "login": login,
        "app": app.map(|a| a.slug),
        "can": can,
    });
    if let Some(refused) = workflow_refused {
        reply["workflow_refused"] = refused;
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_are_read_from_gh_auth_status() {
        let text = "  - Token: gho_****\n  - Token scopes: 'gist', 'read:org', 'repo'\n";
        assert_eq!(
            parse_scopes(text),
            Some(vec!["gist".into(), "read:org".into(), "repo".into()])
        );
        assert_eq!(parse_scopes("  - Token scopes: none"), Some(vec![]));
        assert_eq!(parse_scopes("Logged in to github.com account a"), None);
    }
}
