//! `atlas crew places` and `atlas crew create --on <place>`: where a crewmate can live (`atlas_host::crew::place`),
//! and making one there. On this computer it needs nothing set up: the running hostd (started when there is none)
//! is told to host crewmates. On a server it is the same `crewmate_create` over ssh.

use std::path::Path;

use anyhow::{Context, Result, bail};
use atlas_host::crew::place::{Kind, Place, places};
use atlas_host::{HostClient, paths};
use atlas_i18n::t;
use clap::Args;
use serde_json::{Value, json};

use super::SshPort;
use super::resources::script;
use crate::commands::AtlasCommand;

#[derive(Debug, Args)]
pub struct PlacesArgs {
    /// Print the places as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct CreateArgs {
    /// The crewmate's name
    pub name: String,
    /// Where it lives: `this` (this computer), or the name or id of a server from `atlas crew places`
    #[arg(long, default_value = "this")]
    pub on: String,
    /// What it does
    #[arg(long)]
    pub role: String,
    /// The coding agent that runs its tasks
    #[arg(long, default_value = "claude")]
    pub agent: String,
    /// The permission mode (`ask`, `edits`, `bypass`, `full`); default: the crew's
    #[arg(long)]
    pub approval: Option<String>,
    /// The folder or git URL it works on
    #[arg(long)]
    pub project: Option<String>,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print hostd's reply as JSON
    #[arg(long)]
    pub json: bool,
}

async fn all_places() -> Vec<Place> {
    // Only a running hostd knows the person's other computers; asking must not start one.
    let computers = match HostClient::connect_dir(&paths::base(), "cli").await {
        Ok(c) => c.call("computer_list", json!({})).await.unwrap_or_default(),
        Err(_) => Value::Null,
    };
    places(&atlas_core::paths::atlas_home(), &computers)
}

/// The place `on` names: `this`, an id, or a name (a server's without its service user too).
fn pick<'a>(all: &'a [Place], on: &str) -> Option<&'a Place> {
    if on == "this" {
        return all.iter().find(|p| p.here);
    }
    all.iter().find(|p| {
        p.id == on || p.name == on || p.id.strip_prefix("ssh:") == Some(on) || {
            p.name.split_once('@').is_some_and(|(_, host)| host == on)
        }
    })
}

fn kind_word(kind: Kind) -> String {
    match kind {
        Kind::ThisComputer => t!("cmd_crew_place_kind_this"),
        Kind::Computer => t!("cmd_crew_place_kind_computer"),
        Kind::Server => t!("cmd_crew_place_kind_server"),
    }
}

impl AtlasCommand for PlacesArgs {
    async fn run(self) -> Result<()> {
        let all = all_places().await;
        if self.json {
            println!("{}", json!({ "places": all }));
            return Ok(());
        }
        for p in all {
            let why = match p.why {
                Some(_) => format!("  ({})", t!("cmd_crew_place_no_route")),
                None => String::new(),
            };
            println!("{}  {}{why}", p.name, kind_word(p.kind));
        }
        Ok(())
    }
}

/// `--project` as `crewmate_create` takes it. A folder of this computer is made absolute: hostd does not share the
/// shell's working directory.
fn project(raw: &str, here: bool) -> Result<Value> {
    if raw.contains("://") || raw.starts_with("git@") {
        return Ok(json!({"kind": "git", "url": raw}));
    }
    let path = if here {
        std::path::absolute(Path::new(raw))?
            .to_string_lossy()
            .into_owned()
    } else {
        raw.to_string()
    };
    Ok(json!({"kind": "path", "path": path}))
}

impl CreateArgs {
    fn request(&self, here: bool) -> Result<Value> {
        let mut v = json!({
            "name": self.name,
            "role": self.role,
            "agent": self.agent,
            "engine": {"kind": self.agent},
        });
        if let Some(mode) = &self.approval {
            v["approval"] = json!(mode);
        }
        if let Some(raw) = &self.project {
            v["project"] = project(raw, here)?;
        }
        Ok(v)
    }

    async fn on_this_computer(&self) -> Result<Value> {
        let exe = std::env::current_exe()?;
        let c = atlas_host::client::ensure_in(&paths::base(), &exe, "cli").await?;
        c.call("crew_host_start", json!({})).await?;
        c.call("crewmate_create", self.request(true)?).await
    }

    async fn on_server(&self, target: &str) -> Result<Value> {
        let o = self
            .ssh
            .remote(target)
            .exec(&script("crewmate_create", &self.request(false)?))
            .await?;
        if o.code != 0 {
            let why = if o.stderr.trim().is_empty() {
                o.stdout.trim()
            } else {
                o.stderr.trim()
            };
            bail!("{why}");
        }
        // i18n-ignore: the hostd command name, context of a reply that is not JSON
        serde_json::from_str(o.stdout.trim()).context("crewmate_create")
    }
}

impl AtlasCommand for CreateArgs {
    async fn run(self) -> Result<()> {
        let all = all_places().await;
        let Some(place) = pick(&all, &self.on) else {
            bail!("{}", t!("cmd_crew_place_unknown", name = self.on.as_str()));
        };
        let reply = match (place.kind, place.id.strip_prefix("ssh:")) {
            (Kind::ThisComputer, _) => self.on_this_computer().await?,
            (Kind::Server, Some(target)) => self.on_server(target).await?,
            (Kind::Server, None) => bail!(
                "{}",
                t!("cmd_crew_place_joined", name = place.name.as_str())
            ),
            (Kind::Computer, _) => bail!("{}", t!("cmd_crew_place_no_route")),
        };
        if self.json {
            println!("{reply}");
            return Ok(());
        }
        println!(
            "{}",
            t!(
                "cmd_crew_created",
                name = self.name.as_str(),
                place = place.name.as_str(),
                id = reply["id"].as_str().unwrap_or("")
            )
        );
        if place.here {
            println!("{}", t!("cmd_crew_created_here"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_names_this_computer_or_a_server_by_id_name_or_host() {
        let server = |id: &str, name: &str| Place {
            id: id.into(),
            name: name.into(),
            kind: Kind::Server,
            here: false,
            os: None,
            link: None,
            can_host: true,
            why: None,
        };
        let mut all = places(Path::new("/nonexistent"), &Value::Null);
        all.push(server("ssh:atlas-crew@srv", "atlas-crew@srv"));
        for on in ["ssh:atlas-crew@srv", "atlas-crew@srv", "srv"] {
            assert_eq!(pick(&all, on).unwrap().id, "ssh:atlas-crew@srv", "{on}");
        }
        assert!(pick(&all, "this").unwrap().here);
        assert!(pick(&all, "other").is_none());
    }
}
