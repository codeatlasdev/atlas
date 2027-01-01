//! `atlas channel`: the conversations of several agents and the person, over hostd's `channel_*` commands. The same
//! command for a person and for an agent: hostd tells which from the process that calls, and an agent sees only the
//! channels it is a member of. `--json`, the refusals and the exit codes are those of `atlas agent`.

use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::AtlasCommand;
use super::agent::{Host, Refused, done, text_of};

#[derive(Debug, Args)]
pub struct ChannelArgs {
    #[command(subcommand)]
    pub command: Option<ChannelCommand>,

    /// Print one JSON document
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum ChannelCommand {
    /// The channels you are in, or all of them for a person
    Ls,
    /// A channel, its members and what was said
    Read {
        /// The id of the channel
        id: String,
        /// Only the lines after this number
        #[arg(long, value_name = "SEQ")]
        since: Option<u64>,
    },
    /// Say something in a channel; write @name to wake a member
    Send {
        /// The id of the channel
        id: String,
        /// The message, 8 KB at most
        text: String,
        /// Your id for this message: the same one is never posted twice
        #[arg(long)]
        client_id: Option<String>,
    },
    /// Make a channel in this project
    Create {
        /// What the channel is called
        name: String,
        /// The agents in it, by their names in `atlas agent ls`
        #[arg(required = true)]
        members: Vec<String>,
    },
    /// Put agents in a channel
    Add {
        /// The id of the channel
        id: String,
        /// Their names in `atlas agent ls`
        #[arg(required = true, value_name = "MEMBER")]
        members: Vec<String>,
    },
    /// Leave a channel you are in
    Leave {
        /// The id of the channel
        id: String,
    },
    /// Stop what the members of a channel do for it
    Stop {
        /// The id of the channel
        id: String,
    },
    /// Delete a channel and what was said in it
    Delete {
        /// The id of the channel
        id: String,
    },
}

fn members(v: &Value) -> String {
    let list = v["members"].as_array().map_or(&[][..], Vec::as_slice);
    list.iter()
        .map(|m| format!("@{}", text_of(m, "handle")))
        .collect::<Vec<_>>()
        .join(", ")
}

fn print_list(out: Out, v: &Value) {
    let channels = v["channels"].as_array().map_or(&[][..], Vec::as_slice);
    if channels.is_empty() {
        println!("{}", out.line(Mark::Off, &t!("cmd_channel_none")));
        return;
    }
    let rows: Vec<Vec<String>> = channels
        .iter()
        .map(|c| {
            vec![
                out.strong(text_of(c, "name")),
                out.dim(text_of(c, "id")),
                members(c),
            ]
        })
        .collect();
    for line in out.columns(2, &rows) {
        println!("{line}");
    }
}

fn note_words(line: &Value) -> String {
    let name = text_of(line, "name");
    match text_of(line, "note") {
        "not_delivered" => t!(
            "cmd_channel_note_not_delivered",
            name = name,
            why = text_of(line, "why")
        ),
        "failed" => t!("cmd_channel_note_failed", name = name),
        "stopped" => t!("cmd_channel_note_stopped", name = name),
        "silent" => t!("cmd_channel_note_silent", name = name),
        "wake_limit" => t!("cmd_channel_note_wake_limit"),
        other => other.to_string(),
    }
}

fn print_channel(out: Out, v: &Value) {
    println!(
        "{}  {}",
        out.strong(text_of(v, "name")),
        out.dim(&members(v))
    );
    for line in v["lines"].as_array().into_iter().flatten() {
        match text_of(line, "who") {
            "atlas" => println!("{}", out.line(Mark::Needs, &note_words(line))),
            who => {
                let name = match who {
                    "person" => t!("cmd_channel_person"),
                    _ => text_of(line, "name").to_string(),
                };
                println!("  {}", out.strong(&name));
                for text in text_of(line, "text").lines() {
                    println!("    {text}");
                }
            }
        }
    }
}

fn print_posted(out: Out, v: &Value) {
    println!("{}", out.line(Mark::Done, &t!("cmd_channel_posted")));
    // An agent's post says whom it woke; the person's, whom it went to.
    if let Some(woke) = v["woke"].as_array() {
        let woke: Vec<String> = woke
            .iter()
            .filter_map(Value::as_str)
            .map(|h| format!("@{h}"))
            .collect();
        let line = match woke.is_empty() {
            true => t!("cmd_channel_woke_none"),
            false => t!("cmd_channel_woke", names = woke.join(", ")),
        };
        println!("    {}", out.dim(&line));
    }
}

async fn run(command: ChannelCommand, json_out: bool) -> Result<(), Refused> {
    let out = Out::stdout();
    let host = Host::connect().await?;
    let random = || {
        atlas_core::sys::random_hex(8)
            .map_err(|e| Refused::new("mail.failed", &e.to_string(), "atlas channel ls"))
    };
    match command {
        ChannelCommand::Ls => {
            let v = host.call("channel_list", json!({})).await?;
            done(out, json_out, v, print_list);
        }
        ChannelCommand::Read { id, since } => {
            let v = host
                .call("channel_get", json!({"id": id, "since": since}))
                .await?;
            done(out, json_out, v, print_channel);
        }
        ChannelCommand::Send {
            id,
            text,
            client_id,
        } => {
            let client_id = match client_id {
                Some(id) => id,
                None => random()?,
            };
            let ask = json!({"id": id, "client_id": client_id, "text": text});
            let v = host.call("channel_send", ask).await?;
            done(out, json_out, v, print_posted);
        }
        ChannelCommand::Create { name, members } => {
            let cwd = std::env::current_dir()
                .map_err(|e| Refused::new("mail.failed", &e.to_string(), "atlas channel ls"))?;
            let ask = json!({"project": cwd, "name": name, "members": members});
            let v = host.call("channel_create", ask).await?;
            done(out, json_out, v, |out, v| {
                let line = t!(
                    "cmd_channel_created",
                    name = text_of(v, "name"),
                    id = text_of(v, "id")
                );
                println!("{}", out.line(Mark::Done, &line));
                println!("    {}", out.dim(&self::members(v)));
            });
        }
        ChannelCommand::Add { id, members } => {
            let v = host
                .call("channel_update", json!({"id": id, "add": members}))
                .await?;
            done(out, json_out, v, |out, v| {
                println!("{}", out.line(Mark::Done, &self::members(v)));
            });
        }
        ChannelCommand::Leave { id } => {
            let v = host.call("channel_leave", json!({ "id": id })).await?;
            done(out, json_out, v, |out, _| {
                println!("{}", out.line(Mark::Done, &t!("cmd_channel_left")));
            });
        }
        ChannelCommand::Stop { id } => {
            let v = host.call("channel_stop", json!({ "id": id })).await?;
            done(out, json_out, v, |out, _| {
                println!("{}", out.line(Mark::Done, &t!("cmd_channel_stopped")));
            });
        }
        ChannelCommand::Delete { id } => {
            let v = host.call("channel_delete", json!({ "id": id })).await?;
            done(out, json_out, v, |out, _| {
                println!("{}", out.line(Mark::Done, &t!("cmd_channel_deleted")));
            });
        }
    }
    Ok(())
}

impl AtlasCommand for ChannelArgs {
    async fn run(self) -> Result<()> {
        let json = self.json;
        if let Err(refused) = run(self.command.unwrap_or(ChannelCommand::Ls), json).await {
            refused.print(json);
            std::process::exit(refused.exit);
        }
        Ok(())
    }
}
