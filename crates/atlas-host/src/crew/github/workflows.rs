//! A push GitHub refused because it changes a workflow file and the credential that pushed may not. Changing workflows is
//! a power of its own (it decides what runs with the repository's CI secrets), so no connection has it unless the person
//! chose it. hostd reads the refusal in what the task's `git push` printed, says it in the task's result with the one
//! action, and keeps it for `crew_github_status` until the connection has the permission.

use serde_json::{Value, json};

use crate::server::Hub;

/// Which credential GitHub refused, in GitHub's own words: `login` (the `gh` device login), `app`, or `token`.
fn refused_by(command: &str, output: &str) -> Option<&'static str> {
    if !command.contains("push") {
        return None;
    }
    let line = output
        .lines()
        .find(|l| l.contains("refusing to allow") && l.contains("create or update workflow"))?;
    Some(if line.contains("a GitHub App") {
        "app"
    } else if line.contains("an OAuth App") {
        "login"
    } else {
        "token"
    })
}

fn file(hub: &Hub) -> std::path::PathBuf {
    hub.crew.dir.join("github-push-refused.json")
}

/// The sentence task `task_id` ends with when one of its pushes was refused, `None` otherwise. Read from the command
/// tape, so before it is dropped.
pub(crate) fn note(hub: &Hub, crewmate_id: &str, task_id: &str) -> Option<String> {
    let by = hub
        .crew
        .tape
        .of(task_id)
        .iter()
        .find_map(|c| refused_by(&c.command, c.output.as_deref()?))?;
    // A crewmate's own token is changed where it came from, not by the server's connection.
    if by != "token" {
        let repo = super::app::project_repo(hub, crewmate_id);
        // tree-access: hostd's own file in the crew dir
        let _ = std::fs::write(file(hub), json!({"by": by, "repo": repo}).to_string());
    }
    let lang = hub.crew.telegram.lang();
    Some(match by {
        "app" => atlas_i18n::t_in!(lang, "cmd_hostd_github_push_refused_app"),
        "login" => atlas_i18n::t_in!(lang, "cmd_hostd_github_push_refused_login"),
        _ => atlas_i18n::t_in!(lang, "cmd_hostd_github_push_refused_token"),
    })
}

/// The last refused push that the connection still cannot make: `{by, repo}`.
pub(super) fn still_refused(
    hub: &Hub,
    scopes: Option<&[String]>,
    logged_in: bool,
    app: Option<&Value>,
) -> Option<Value> {
    // tree-access: hostd's own file in the crew dir
    let v: Value = serde_json::from_slice(&std::fs::read(file(hub)).ok()?).ok()?;
    let lacks = match v["by"].as_str()? {
        "app" => app.is_some_and(|permissions| permissions.get("workflows").is_none()),
        _ => logged_in && !scopes.is_some_and(|s| s.iter().any(|s| s == "workflow")),
    };
    lacks.then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_refused_push_of_a_workflow_is_one() {
        let said = |who: &str| {
            format!(
                " ! [remote rejected] x -> x (refusing to allow {who} to create or update workflow `.github/workflows/ci.yml` without `workflow` scope)"
            )
        };
        assert_eq!(refused_by("git push", &said("an OAuth App")), Some("login"));
        assert_eq!(refused_by("git push", &said("a GitHub App")), Some("app"));
        assert_eq!(
            refused_by("git push", &said("a Personal Access Token")),
            Some("token")
        );
        // The same words read from a log are not a push that was refused.
        assert_eq!(refused_by("cat ci.log", &said("an OAuth App")), None);
        assert_eq!(refused_by("git push", "Everything up-to-date"), None);
    }
}
