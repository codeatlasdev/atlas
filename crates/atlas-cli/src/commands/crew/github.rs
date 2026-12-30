//! `atlas crew github <ssh-target>`: what the server's GitHub connection lets its crewmates do, and why not when it cannot.
//! It asks the running hostd the same command the desktop sends (`crew_github_status`); `--json` prints its reply.

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::Args;
use serde_json::{Value, json};

use super::{SshPort, resources::script};
use crate::commands::AtlasCommand;

#[derive(Debug, Args)]
pub struct GithubArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print the reply as JSON
    #[arg(long)]
    pub json: bool,
}

/// One row of the four: whether it works, and the reason's own sentence when it does not.
fn row(capability: &str, can: &Value) -> String {
    let name = match capability {
        "clone" => t!("cmd_github_clone"),
        "open_prs" => t!("cmd_github_open_prs"),
        "comment_prs" => t!("cmd_github_comment_prs"),
        _ => t!("cmd_github_ci_status"),
    };
    if can["ok"] == true {
        return format!("✓ {name}");
    }
    let repo = can["repo"].as_str().unwrap_or_default();
    let url = can["url"].as_str().unwrap_or_default();
    let why = match can["why"].as_str().unwrap_or_default() {
        "not_connected" => t!("cmd_github_why_not_connected"),
        "scope" => t!("cmd_github_why_scope"),
        "org_approval" => t!("cmd_github_why_org_approval", repo = repo, url = url),
        "sso" => t!("cmd_github_why_sso", repo = repo, url = url),
        "no_access" => t!("cmd_github_why_no_access", repo = repo, url = url),
        "read_only" => t!("cmd_github_why_read_only", repo = repo, url = url),
        "app_not_installed" => t!("cmd_github_why_app_not_installed", url = url),
        "app_permission" => t!("cmd_github_why_app_permission", url = url),
        "isolated" => t!("cmd_github_why_isolated"),
        "gh_missing" => t!("cmd_github_why_gh_missing", url = url),
        _ => t!("cmd_github_why_unreachable"),
    };
    format!("✗ {name}: {why}")
}

fn lines(server: &str, status: &Value) -> Vec<String> {
    let mut out = vec![t!("cmd_github_title", server = server)];
    let (login, app) = (status["login"].as_str(), status["app"].as_str());
    out.extend(login.map(|l| t!("cmd_github_account", login = l)));
    out.extend(app.map(|a| t!("cmd_github_app", name = a)));
    if login.is_none() && app.is_none() {
        out.push(t!("cmd_github_none"));
    }
    let Some(can) = status.get("can") else {
        out.push(t!("cmd_github_old", server = server));
        return out;
    };
    out.extend(
        ["clone", "open_prs", "comment_prs", "ci_status"]
            .iter()
            .map(|c| row(c, &can[*c])),
    );
    if status.get("workflow_refused").is_some() {
        out.push(t!("cmd_github_workflow_refused"));
    }
    out
}

impl AtlasCommand for GithubArgs {
    async fn run(self) -> Result<()> {
        let o = self
            .ssh
            .remote(&self.ssh_target)
            .exec(&script("crew_github_status", &json!({})))
            .await?;
        if o.code != 0 {
            let why = if o.stderr.trim().is_empty() {
                o.stdout.trim()
            } else {
                o.stderr.trim()
            };
            bail!(
                "{}",
                t!(
                    "cmd_crew_prs_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        let reply: Value = serde_json::from_str(o.stdout.trim()).with_context(|| {
            t!(
                "cmd_crew_prs_failed",
                target = self.ssh_target.as_str(),
                reason = o.stdout.trim()
            )
        })?;
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
            return Ok(());
        }
        for l in lines(&self.ssh_target, &reply) {
            println!("{l}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The replies a real hostd wrote (`testdata/crew/crew_github_status.json`): a row that fails says where to fix it.
    #[test]
    fn a_row_that_fails_says_why_and_where() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../../testdata/crew/crew_github_status.json"
        ))
        .unwrap();
        let out = lines("box", &fixture["app_not_installed"]).join("\n");
        assert!(
            out.contains("https://github.com/apps/atlas-crew-box/installations/new"),
            "{out}"
        );
        assert!(!out.contains('✓'), "{out}");
        let out = lines("box", &fixture["logged_in"]).join("\n");
        assert!(out.contains("alice") && !out.contains('✗'), "{out}");
    }
}
