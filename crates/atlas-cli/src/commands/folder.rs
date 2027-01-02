//! `atlas folder`: the folders a person keeps a project's chats and crewmates in, over hostd's `project_folder_*`
//! commands. `--json` is one document with `ok`, and on a refusal `code` and `message`. Exit 0 done, 1 refused.

use std::path::PathBuf;

use anyhow::Result;
use atlas_core::progress::Coded;
use atlas_host::client::HostClient;
use atlas_host::folders;
use atlas_host::paths;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use clap::{Args, Subcommand};
use serde_json::{Value, json};

#[derive(Debug, Args)]
pub struct FolderArgs {
    #[command(subcommand)]
    pub command: FolderCommand,

    /// Print one JSON document
    #[arg(long, global = true)]
    pub json: bool,

    /// The project: any folder inside it (default: where you are)
    #[arg(long, global = true, value_name = "DIR")]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum FolderCommand {
    /// The folders of the project and what is in each
    #[command(alias = "ls")]
    List,
    /// Make a folder
    Create {
        name: String,
        /// gray, red, orange, yellow, green, blue or purple
        #[arg(long)]
        color: Option<String>,
        /// folder, star, bug, rocket, flask, book, bolt or heart
        #[arg(long)]
        icon: Option<String>,
    },
    /// Give a folder another name
    Rename {
        /// Its name or id
        folder: String,
        name: String,
    },
    /// Put a chat or a crewmate in a folder
    Move {
        /// chat:<conversation> or crewmate:<server>/<id>
        item: String,
        /// The folder's name or id; left out, it goes back to the list
        #[arg(long)]
        to: Option<String>,
    },
    /// Pin a chat or a crewmate of the project: it is shown first, also while closed
    Pin {
        /// chat:<conversation> or crewmate:<server>/<id>
        item: String,
    },
    /// Take a pin away
    Unpin {
        /// chat:<conversation> or crewmate:<server>/<id>
        item: String,
    },
    /// Delete a folder; what is in it goes back to the list
    #[command(alias = "rm")]
    Delete {
        /// Its name or id
        folder: String,
    },
}

/// What a refusal says to a person.
fn sentence(c: &Coded) -> String {
    let arg = |k: &str| match c.args.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    match c.code {
        folders::NOT_FOUND if c.args.contains_key("project") => {
            t!("cmd_folder_no_project", path = arg("project"))
        }
        folders::NOT_FOUND => t!("cmd_folder_unknown", folder = arg("id")),
        folders::NAME_TAKEN => t!("cmd_folder_name_taken", name = arg("name")),
        folders::BAD_NAME => t!("cmd_folder_bad_name", max = arg("max")),
        folders::BAD_ITEM => t!("cmd_folder_bad_item"),
        folders::BAD_LOOK => t!("cmd_folder_bad_look", value = arg("value")),
        folders::UNREADABLE => t!("cmd_folder_unreadable", path = arg("path")),
        _ => c.message.clone(),
    }
}

fn refuse(e: &anyhow::Error, json_output: bool) -> ! {
    let coded = e.downcast_ref::<Coded>();
    if json_output {
        println!(
            "{}",
            json!({"ok": false, "code": coded.map_or("error", |c| c.code),
                   "message": coded.map_or_else(|| format!("{e:#}"), |c| c.message.clone())})
        );
    } else {
        let words = coded.map_or_else(|| format!("{e:#}"), sentence);
        eprintln!("{}", Out::stderr().line(Mark::Failed, &words));
    }
    std::process::exit(1);
}

/// The folder `who` names among `folders`, by id or by name.
fn find<'a>(folders: &'a [Value], who: &str) -> Result<&'a str> {
    let lower = who.to_lowercase();
    folders
        .iter()
        .find(|f| f["id"] == who)
        .or_else(|| {
            folders.iter().find(|f| {
                f["name"]
                    .as_str()
                    .is_some_and(|n| n.to_lowercase() == lower)
            })
        })
        .and_then(|f| f["id"].as_str())
        .ok_or_else(|| {
            Coded::new(
                folders::NOT_FOUND,
                json!({"id": who}),
                format!("no folder {who}"),
            )
            .into()
        })
}

impl FolderArgs {
    pub async fn run(self) -> Result<()> {
        let json_output = self.json;
        if let Err(e) = self.act().await {
            refuse(&e, json_output);
        }
        Ok(())
    }

    async fn act(self) -> Result<()> {
        let dir = paths::base();
        let host = match HostClient::connect_dir(&dir, "cli").await {
            Ok(host) => host,
            Err(_) => atlas_host::client::ensure_in(&dir, &std::env::current_exe()?, "cli").await?,
        };
        let info = host.call("info", json!({})).await?;
        if !info["caps"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c == folders::CAP))
        {
            anyhow::bail!(t!(
                "cmd_folder_hostd_old",
                command = "atlas hostd --reconcile"
            ));
        }
        let project = match self.project {
            Some(p) => std::path::absolute(p)?,
            None => std::env::current_dir()?,
        };
        let list = || async {
            let v = host
                .call("project_folder_list", json!({"project": project}))
                .await?;
            anyhow::Ok(v["folders"].as_array().cloned().unwrap_or_default())
        };
        let (mut reply, done) = match self.command {
            FolderCommand::List => {
                let v = host
                    .call("project_folder_list", json!({"project": project}))
                    .await?;
                if !self.json {
                    print_list(
                        v["folders"].as_array().map_or(&[][..], Vec::as_slice),
                        v["pins"].as_array().map_or(&[][..], Vec::as_slice),
                    );
                    return Ok(());
                }
                (v, String::new())
            }
            FolderCommand::Pin { item } => {
                let v = host
                    .call(
                        "project_folder_pin",
                        json!({"project": project, "item": item, "pinned": true}),
                    )
                    .await?;
                (v, t!("cmd_folder_pinned", item = item.as_str()))
            }
            FolderCommand::Unpin { item } => {
                let v = host
                    .call(
                        "project_folder_pin",
                        json!({"project": project, "item": item, "pinned": false}),
                    )
                    .await?;
                (v, t!("cmd_folder_unpinned", item = item.as_str()))
            }
            FolderCommand::Create { name, color, icon } => {
                let v = host
                    .call(
                        "project_folder_create",
                        json!({"project": project, "name": name, "color": color, "icon": icon}),
                    )
                    .await?;
                let words = t!("cmd_folder_created", name = text(&v["name"]));
                (json!({ "folder": v }), words)
            }
            FolderCommand::Rename { folder, name } => {
                let folders = list().await?;
                let id = find(&folders, &folder)?;
                let v = host
                    .call("project_folder_update", json!({"id": id, "name": name}))
                    .await?;
                let words = t!("cmd_folder_renamed", name = text(&v["name"]));
                (json!({ "folder": v }), words)
            }
            FolderCommand::Move { item, to } => {
                let folder = match &to {
                    Some(to) => Some(find(&list().await?, to)?.to_string()),
                    None => None,
                };
                let v = host
                    .call(
                        "project_folder_put",
                        json!({"item": item, "folder": folder}),
                    )
                    .await?;
                let words = match &to {
                    Some(to) => t!(
                        "cmd_folder_moved",
                        item = item.as_str(),
                        folder = to.as_str()
                    ),
                    None => t!("cmd_folder_moved_out", item = item.as_str()),
                };
                (v, words)
            }
            FolderCommand::Delete { folder } => {
                let folders = list().await?;
                let id = find(&folders, &folder)?;
                let v = host
                    .call("project_folder_delete", json!({"id": id}))
                    .await?;
                let words = t!("cmd_folder_deleted", name = text(&v["folder"]["name"]));
                (v, words)
            }
        };
        if self.json {
            reply["ok"] = true.into();
            println!("{reply}");
        } else {
            println!("{}", Out::stdout().line(Mark::Done, &done));
        }
        Ok(())
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn print_list(folders: &[Value], pins: &[Value]) {
    if !pins.is_empty() {
        println!("{}", t!("cmd_folder_pins"));
        for item in pins {
            println!("  {}", text(item));
        }
    }
    if folders.is_empty() && pins.is_empty() {
        println!("{}", t!("cmd_folder_none"));
        return;
    }
    for f in folders {
        println!("{}  ({})", text(&f["name"]), text(&f["id"]));
        for item in f["items"].as_array().into_iter().flatten() {
            println!("  {}", text(item));
        }
    }
}
