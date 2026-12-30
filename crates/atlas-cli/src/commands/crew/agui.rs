//! `atlas crew agui <ssh-target> …`: the tokens of a crew server's AG-UI endpoint (#707, #1317). It asks the running hostd through its
//! client (`atlas hostd --crew-call`) the commands the desktop sends (`crew_agui_get`, `crew_agui_token_create`,
//! `crew_agui_token_revoke`), as the crew user, who is the owner. `--json` prints hostd's reply untouched; a secret is in the reply
//! of `create` only, once.

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::SshPort;
use super::resources::script;
use crate::commands::AtlasCommand;

#[derive(Debug, Args)]
pub struct AguiArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print hostd's reply as JSON
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub action: Option<Action>,
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Where the endpoint listens and its live tokens (the default)
    List,
    /// Mint a token: its secret is printed once and never stored
    Create(CreateArgs),
    /// Revoke a token: its open streams end within a second
    Revoke {
        /// The token's id (see `list`)
        id: String,
    },
}

#[derive(Debug, Args)]
pub struct CreateArgs {
    /// A name for the token (the app that holds it: it is what the team reads in "Eduardo (via Koatla)")
    pub name: String,
    /// Let the token start runs and answer cards, not only watch them
    #[arg(long)]
    pub act: bool,
    /// The crewmate ids it reaches (repeat for several); default every crewmate
    #[arg(long = "crewmate", value_name = "ID")]
    pub crewmates: Vec<String>,
    /// Its runs count as your own automation. Without it every call of a run waits for you. Never applies to end users
    #[arg(long, requires = "act", conflicts_with = "end_users")]
    pub trusted: bool,
    /// An app's token: every request names the person it is for (`forwardedProps["dev.atlas"].end_user`), who has a conversation
    /// and limits of their own; their runs are always a stranger's and read-only
    #[arg(long, requires = "act")]
    pub end_users: bool,
    /// With --end-users: each person's open streams (default 2)
    #[arg(long, value_name = "N", requires = "end_users")]
    pub end_user_streams: Option<usize>,
    /// With --end-users: each person's run starts an hour (default 10)
    #[arg(long, value_name = "N", requires = "end_users")]
    pub end_user_runs: Option<usize>,
    /// The token stops working after this many days
    #[arg(long, value_name = "DAYS")]
    pub expires_in_days: Option<u64>,
}

/// The hostd command and its arguments for `action`.
pub fn call(action: &Action) -> (&'static str, Value) {
    match action {
        Action::List => ("crew_agui_get", json!({})),
        Action::Revoke { id } => ("crew_agui_token_revoke", json!({"id": id})),
        Action::Create(a) => {
            let mut v = json!({
                "name": a.name,
                "scopes": if a.act { json!(["read", "act"]) } else { json!(["read"]) },
                "crewmates": if a.crewmates.is_empty() { vec!["*".to_string()] } else { a.crewmates.clone() },
                "trusted": a.trusted,
            });
            if a.end_users {
                v["end_users"] = json!(true);
            }
            if let Some(n) = a.end_user_streams {
                v["end_user_streams"] = json!(n);
            }
            if let Some(n) = a.end_user_runs {
                v["end_user_runs"] = json!(n);
            }
            if let Some(d) = a.expires_in_days {
                v["expires_in_days"] = json!(d);
            }
            ("crew_agui_token_create", v)
        }
    }
}

/// One token as a line: id, name, the start of its secret, what it may do.
fn token_line(t: &Value) -> String {
    let scope = if t["scopes"]
        .as_array()
        .is_some_and(|s| s.iter().any(|x| x == "act"))
    {
        t!("cmd_crew_agui_scope_act")
    } else {
        t!("cmd_crew_agui_scope_read")
    };
    let mut flags = vec![scope];
    if t["end_users"] == json!(true) {
        flags.push(t!(
            "cmd_crew_agui_end_users",
            streams = t["end_user_streams"].as_u64().unwrap_or(0),
            runs = t["end_user_runs"].as_u64().unwrap_or(0)
        ));
    } else if t["trusted"] == json!(true) {
        flags.push(t!("cmd_crew_agui_trusted"));
    }
    format!(
        "{}  {}  {}…  {}",
        t["id"].as_str().unwrap_or_default(),
        t["name"].as_str().unwrap_or_default(),
        t["prefix"].as_str().unwrap_or_default(),
        flags.join(", ")
    )
}

/// The reply of `crew_agui_get` as lines: where it listens, then the live tokens.
pub fn list_lines(reply: &Value) -> Vec<String> {
    let l = &reply["listener"];
    let mut out = vec![if l["running"] == json!(true) {
        t!(
            "cmd_crew_agui_listening",
            addr = l["addr"].as_str().unwrap_or_default()
        )
    } else {
        t!("cmd_crew_agui_off")
    }];
    let live: Vec<&Value> = reply["tokens"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["revoked"] != json!(true))
        .collect();
    if live.is_empty() {
        out.push(t!("cmd_crew_agui_no_tokens"));
    }
    out.extend(live.into_iter().map(token_line));
    out
}

impl AtlasCommand for AguiArgs {
    async fn run(self) -> Result<()> {
        let action = self.action.as_ref().unwrap_or(&Action::List);
        let (cmd, args) = call(action);
        let o = self
            .ssh
            .remote(&self.ssh_target)
            .exec(&script(cmd, &args))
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
                    "cmd_crew_agui_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        let reply: Value = serde_json::from_str(o.stdout.trim())
            .with_context(|| t!("cmd_crew_agui_bad_reply", reply = o.stdout.trim()))?;
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
            return Ok(());
        }
        match action {
            Action::List => list_lines(&reply).iter().for_each(|l| println!("{l}")),
            Action::Create(a) => {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                    t!("cmd_crew_agui_created", name = a.name.as_str())
                );
                println!("{}", reply["secret"].as_str().unwrap_or_default());
            }
            Action::Revoke { id } => {
                if reply["revoked"] == json!(true) {
                    println!(
                        "  {} {}",
                        atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                        t!("cmd_crew_agui_revoked", id = id.as_str())
                    );
                } else {
                    bail!("{}", t!("cmd_crew_agui_not_found", id = id.as_str()));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(f: impl FnOnce(&mut CreateArgs)) -> Action {
        let mut a = CreateArgs {
            name: "Koatla".into(),
            act: true,
            crewmates: vec![],
            trusted: false,
            end_users: false,
            end_user_streams: None,
            end_user_runs: None,
            expires_in_days: None,
        };
        f(&mut a);
        Action::Create(a)
    }

    // The commands go through `atlas hostd --crew-call`, which refuses what is not in its list: checked here, not on a server.
    #[test]
    fn every_command_the_agui_command_sends_is_one_hostd_runs() {
        for a in [
            Action::List,
            Action::Revoke { id: "t".into() },
            create(|_| {}),
        ] {
            let (cmd, _) = call(&a);
            assert!(crate::commands::hostd::CREW_CALLS.contains(&cmd), "{cmd}");
        }
    }

    // What `create --end-users` sends is what hostd's `crew_agui_token_create` reads: the flag and the limits, nothing else added.
    #[test]
    fn an_end_users_token_sends_the_flag_and_the_limits_it_was_given() {
        let (cmd, v) = call(&create(|a| {
            a.end_users = true;
            a.end_user_runs = Some(5);
        }));
        assert_eq!(cmd, "crew_agui_token_create");
        assert_eq!(v["end_users"], json!(true));
        assert_eq!(v["end_user_runs"], json!(5));
        assert!(v.get("end_user_streams").is_none());
        assert_eq!(v["crewmates"], json!(["*"]));
        assert_eq!(v["scopes"], json!(["read", "act"]));
        let (_, plain) = call(&create(|_| {}));
        assert!(plain.get("end_users").is_none());
    }

    #[test]
    fn the_list_says_which_tokens_are_an_apps_and_what_each_person_may_do() {
        let reply = json!({
            "listener": {"running": true, "addr": "127.0.0.1:4780"},
            "tokens": [
                {"id": "a", "name": "dash", "prefix": "atlas_agui_aa", "scopes": ["act"], "trusted": true, "end_users": false},
                {"id": "b", "name": "Koatla", "prefix": "atlas_agui_bb", "scopes": ["act"], "end_users": true,
                 "end_user_streams": 2, "end_user_runs": 10},
                {"id": "c", "name": "old", "prefix": "atlas_agui_cc", "scopes": ["read"], "revoked": true},
            ],
        });
        let lines = list_lines(&reply);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].contains("127.0.0.1:4780"));
        assert!(
            lines[1].contains("dash") && lines[1].contains("trusted"),
            "{}",
            lines[1]
        );
        assert!(
            lines[2].contains("Koatla")
                && lines[2].contains("end users")
                && lines[2].contains("10 runs an hour"),
            "{}",
            lines[2]
        );
    }
}
