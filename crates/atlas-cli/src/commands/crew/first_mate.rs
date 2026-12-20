//! `atlas crew first-mate <ssh-target> [<crewmate>] [--none] [--group ID]`: the crewmate that takes the messages that name no
//! crewmate (#1259). It asks the running hostd through its client (`atlas hostd --crew-call`), as the crew user, the commands the
//! apps send (`crewmate_list`, `crewmate_set_first_mate`); the crew user is the owner, so no role refuses it. `--json` prints
//! hostd's reply untouched.

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::Args;
use serde_json::{Value, json};

use super::SshPort;
use super::resources::script;
use crate::commands::AtlasCommand;

#[derive(Debug, Args)]
pub struct FirstMateArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    /// The crewmate to make the first mate, by name or id; without it, show who is
    #[arg(conflicts_with = "none")]
    pub crewmate: Option<String>,
    /// Take the mark off instead (the crewmates in no group, or --group)
    #[arg(long)]
    pub none: bool,
    /// With --none: the id of the crew group whose first mate is taken off
    #[arg(long, value_name = "ID", requires = "none")]
    pub group: Option<String>,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print hostd's reply as JSON
    #[arg(long)]
    pub json: bool,
}

/// The crewmate of `list` (`crewmate_list`) that `word` names: its id, or its name without regard to case.
fn find<'a>(list: &'a Value, word: &str) -> Result<&'a Value> {
    let all: Vec<&Value> = list["crewmates"].as_array().into_iter().flatten().collect();
    if let Some(c) = all.iter().find(|c| c["id"] == word) {
        return Ok(c);
    }
    let named: Vec<&&Value> = all
        .iter()
        .filter(|c| {
            c["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(word))
        })
        .collect();
    match named.as_slice() {
        [one] => Ok(one),
        [] => bail!("{}", t!("cmd_crew_first_mate_not_found", name = word)),
        _ => bail!("{}", t!("cmd_crew_first_mate_ambiguous", name = word)),
    }
}

/// One line per first mate of `list`: who, and for which scope.
pub fn lines(list: &Value) -> Vec<String> {
    let marked: Vec<&Value> = list["crewmates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["first_mate"] == json!(true))
        .collect();
    if marked.is_empty() {
        return vec![t!("cmd_crew_first_mate_nobody")];
    }
    marked
        .iter()
        .map(|c| {
            let scope = match c["group"].as_str() {
                Some(g) => t!("cmd_crew_first_mate_scope_group", group = g),
                None => t!("cmd_crew_first_mate_scope_server"),
            };
            t!(
                "cmd_crew_first_mate_line",
                name = c["name"].as_str().unwrap_or_default(),
                id = c["id"].as_str().unwrap_or_default(),
                scope = scope
            )
        })
        .collect()
}

impl FirstMateArgs {
    /// `cmd` on the server, as the crew user: hostd's reply.
    async fn ask(&self, cmd: &str, args: &Value) -> Result<Value> {
        let o = self
            .ssh
            .remote(&self.ssh_target)
            .exec(&script(cmd, args))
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
                    "cmd_crew_first_mate_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        serde_json::from_str(o.stdout.trim())
            .with_context(|| t!("cmd_crew_first_mate_bad_reply", reply = o.stdout.trim()))
    }
}

impl AtlasCommand for FirstMateArgs {
    async fn run(self) -> Result<()> {
        let (reply, said) = if self.none {
            let mut args = json!({"id": null});
            if let Some(g) = &self.group {
                args["group"] = json!(g);
            }
            let r = self.ask("crewmate_set_first_mate", &args).await?;
            (r, vec![t!("cmd_crew_first_mate_cleared")])
        } else if let Some(word) = &self.crewmate {
            let list = self.ask("crewmate_list", &json!({})).await?;
            let c = find(&list, word)?;
            let (id, name) = (
                c["id"].as_str().unwrap_or_default().to_string(),
                c["name"].as_str().unwrap_or_default().to_string(),
            );
            let r = self
                .ask("crewmate_set_first_mate", &json!({"id": id}))
                .await?;
            (
                r,
                vec![t!("cmd_crew_first_mate_made", name = name.as_str())],
            )
        } else {
            let list = self.ask("crewmate_list", &json!({})).await?;
            let said = lines(&list);
            (list, said)
        };
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
        } else {
            for l in said {
                println!("{l}");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Value {
        json!({"crewmates": [
            {"id": "a1", "name": "Ana", "first_mate": true},
            {"id": "b2", "name": "Bruno", "group": "g9", "first_mate": true},
            {"id": "c3", "name": "Cris"},
            {"id": "c4", "name": "cris"},
        ]})
    }

    // A crewmate is found by its id, or by its name without regard to case; a name two crewmates share is not guessed.
    #[test]
    fn a_crewmate_is_named_by_id_or_by_a_name_that_is_its_alone() {
        let l = list();
        assert_eq!(find(&l, "a1").unwrap()["name"], "Ana");
        assert_eq!(find(&l, "bruno").unwrap()["id"], "b2");
        assert!(find(&l, "Cris").is_err(), "two crewmates share it");
        assert!(find(&l, "Nobody").is_err());
    }

    // One line per first mate, naming the scope: the crewmates in no group, or the group.
    #[test]
    fn the_first_mates_are_listed_with_their_scope() {
        let out = lines(&list());
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[0].contains("Ana") && out[0].contains(&t!("cmd_crew_first_mate_scope_server")));
        assert!(out[1].contains("Bruno") && out[1].contains("g9"), "{out:?}");
        assert_eq!(
            lines(&json!({"crewmates": [{"id": "x", "name": "X"}]})),
            [t!("cmd_crew_first_mate_nobody")]
        );
    }
}
