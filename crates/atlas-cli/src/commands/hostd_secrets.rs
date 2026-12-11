//! (i18n: every message here is for `atlas crew secrets`, which prints its own; this flag is hidden and run over ssh.)
//!
//! `atlas hostd --crew-secrets ACTION`: list, revoke, restore or move the secrets of a crew, from a person's shell. `atlas
//! crew secrets <ssh-target> …` runs this on the server as the crew user and prints what it answers: one JSON object,
//! the reply of the hostd command the phone and the desktop send (`crewmate_secrets`, `group_secrets`,
//! `crew_secret_revoke`, `crew_secret_restore`, `crew_secret_mode_set`). Never a value.

use std::path::Path;

use anyhow::{Result, anyhow, bail};
use atlas_host::HostClient;
use serde_json::{Value, json};

/// The request an action and its arguments make: `(command, arguments)`, or `None` for `list` of every owner.
pub(crate) fn request(
    action: &str,
    owner: Option<&str>,
    name: Option<&str>,
    mode: Option<&str>,
    all: bool,
) -> Result<Option<(&'static str, Value)>> {
    let who = |key: bool| -> Result<Value> {
        let (scope, id) = owner
            .and_then(|o| o.split_once(':'))
            // i18n-ignore: hidden flag run over ssh by `atlas crew secrets`, which words its own errors
            .ok_or_else(|| anyhow!("--secret-owner is crewmate:<id> or group:<id>"))?;
        match scope {
            "crewmate" => Ok(if key {
                json!({"crewmate": id})
            } else {
                json!({"id": id})
            }),
            "group" => Ok(if key {
                json!({"group": id})
            } else {
                json!({"id": id})
            }),
            // i18n-ignore: hidden flag run over ssh by `atlas crew secrets`, which words its own errors
            _ => bail!("--secret-owner is crewmate:<id> or group:<id>"),
        }
    };
    let with = |mut base: Value, extra: Value| {
        if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
            b.extend(e.clone());
        }
        base
    };
    // i18n-ignore: hidden flag run over ssh by `atlas crew secrets`, which words its own errors
    let name = || name.ok_or_else(|| anyhow!("--secret-name is required"));
    Ok(Some(match action {
        "list" => match owner {
            None => return Ok(None),
            Some(o) if o.starts_with("group:") => ("group_secrets", who(false)?),
            Some(_) => ("crewmate_secrets", who(false)?),
        },
        "revoke" => (
            "crew_secret_revoke",
            with(who(true)?, json!({"name": name()?})),
        ),
        "restore" => (
            "crew_secret_restore",
            with(who(true)?, json!({"name": name()?})),
        ),
        "mode" => (
            "crew_secret_mode_set",
            with(
                who(true)?,
                json!({
                    "name": if all { "" } else { name()? },
                    // i18n-ignore: hidden flag run over ssh by `atlas crew secrets`, which words its own errors
                    "mode": mode.ok_or_else(|| anyhow!("--secret-mode is required"))?,
                    "all": all,
                }),
            ),
        ),
        // i18n-ignore: hidden flag run over ssh by `atlas crew secrets`, which words its own errors
        other => bail!("unknown secrets action {other}"),
    }))
}

pub(crate) async fn run(
    dir: &Path,
    action: &str,
    owner: Option<&str>,
    name: Option<&str>,
    mode: Option<&str>,
    all: bool,
) -> Result<()> {
    let c = HostClient::connect_dir(dir, "cli")
        .await
        // i18n-ignore: hidden flag run over ssh by `atlas crew secrets`, which words its own errors
        .map_err(|_| anyhow!("hostd is not running in {}", dir.display()))?;
    let out = match request(action, owner, name, mode, all)? {
        Some((cmd, args)) => c.call(cmd, args).await?,
        None => {
            // Every owner: each group, then each crewmate.
            let mut owners = Vec::new();
            for g in c.call("group_list", json!({})).await?["groups"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let id = g["id"].as_str().unwrap_or_default();
                let l = c.call("group_secrets", json!({"id": id})).await?;
                owners.push(
                    json!({"scope": "group", "id": id, "name": g["name"], "secrets": l["secrets"]}),
                );
            }
            for m in c.call("crewmate_list", json!({})).await?["crewmates"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let id = m["id"].as_str().unwrap_or_default();
                let l = c.call("crewmate_secrets", json!({"id": id})).await?;
                owners.push(json!({"scope": "crewmate", "id": id, "name": m["name"], "secrets": l["secrets"]}));
            }
            json!({"owners": owners})
        }
    };
    println!("{out}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_become_the_commands_the_phone_and_the_desktop_send() {
        let (cmd, args) = request("revoke", Some("group:g1"), Some("NPM_TOKEN"), None, false)
            .unwrap()
            .unwrap();
        assert_eq!(cmd, "crew_secret_revoke");
        assert_eq!(args, json!({"group": "g1", "name": "NPM_TOKEN"}));
        let (cmd, args) = request("mode", Some("crewmate:c1"), None, Some("lease"), true)
            .unwrap()
            .unwrap();
        assert_eq!(cmd, "crew_secret_mode_set");
        assert_eq!(
            args,
            json!({"crewmate": "c1", "name": "", "mode": "lease", "all": true})
        );
        assert!(request("list", None, None, None, false).unwrap().is_none());
        assert!(request("revoke", None, Some("X"), None, false).is_err());
        assert!(request("revoke", Some("crewmate:c1"), None, None, false).is_err());
        assert!(request("mode", Some("crewmate:c1"), Some("X"), None, false).is_err());
    }
}
