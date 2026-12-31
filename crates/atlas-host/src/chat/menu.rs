//! What `/` offers in a chat: every command, skill and MCP prompt its engine says it takes, in one shape whatever the
//! engine. The engine is asked, never this code: each driver hands its own list to the reader of its format here.

use std::borrow::Cow;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::driver::{BYPASS, Options, Outs};
use super::journal::Input;
use super::session::Inner;
use super::{commands, models, servers};
use crate::server::Hub;
use atlas_core::progress::Failure;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    #[default]
    Command,
    Skill,
    /// A prompt of an MCP server.
    Prompt,
}

/// A thing a person can start with `/`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CommandInfo {
    /// What is typed after the `/`, the same whatever the engine calls it.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub kind: Kind,
    /// Its arguments as the engine writes them: `[focus]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subs: Vec<Sub>,
    /// Whose it is: `yours`, `project`, or the name of the plugin or server it came with. None: the engine's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// What the engine is sent for it, where that is not `/name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// The engine also takes it in the middle of a message.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub midway: bool,
}

/// A first argument with a meaning of its own: `list` of `/mcp`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Sub {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// `chat_commands`: what the engine of `conversation` told it, or before it started (and for an `agent` with no chat) what
/// the engine last said outside any project: `here` is false then, and a project's own are still to come.
pub(super) fn answer(
    hub: &Arc<Hub>,
    conversation: Option<&str>,
    agent: Option<String>,
) -> Result<Value, Failure> {
    if let Some(id) = conversation {
        return Ok(commands::chat(hub, id)?.with(hub, |inner, cx, out| {
            inner.look_again(out);
            let said = inner.options();
            let commands = if said.listed {
                Cow::Borrowed(&said.commands)
            } else {
                Cow::Owned(models::commands(&hub.dir, &inner.record.agent))
            };
            let servers = if said.servers.is_empty() {
                let home = commands::home(cx.hub);
                servers::written(inner.adapter.as_ref(), &home, &inner.record.cwd, &commands)
            } else {
                said.servers.clone()
            };
            json!({"agent": inner.record.agent, "commands": commands, "servers": servers, "here": said.listed})
        }));
    }
    let agent = agent.unwrap_or_default();
    let list = models::commands(&hub.dir, &agent);
    Ok(json!({"agent": agent, "commands": list, "servers": [], "here": false}))
}

/// `text` as the engine takes it: a person writes `/bun` whatever the engine, one wants `$bun` and another `/skill:bun`.
/// Only what opens the message, or anywhere in it what the engine takes there.
pub(crate) fn spoken<'a>(text: &'a str, commands: &[CommandInfo]) -> Cow<'a, str> {
    let word = |at: usize| {
        let rest = &text[at + 1..];
        let end = rest.find(|c: char| c.is_whitespace() || ".,;!?)".contains(c));
        &rest[..end.unwrap_or(rest.len())]
    };
    let mut out = String::new();
    let mut done = 0;
    for (at, _) in text.match_indices('/') {
        let opens = text[..at].trim().is_empty();
        if !opens && !text[..at].ends_with(char::is_whitespace) {
            continue;
        }
        let name = word(at);
        let named = |c: &&CommandInfo| {
            (opens || c.midway) && (c.name == name || c.aliases.iter().any(|a| a == name))
        };
        if let Some(run) = commands.iter().find(named).and_then(|c| c.run.as_deref()) {
            out.push_str(&text[done..at]);
            out.push_str(run);
            done = at + 1 + name.len();
        }
    }
    if done == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[done..]);
    Cow::Owned(out)
}

impl Inner {
    fn look_again(&mut self, out: &mut Outs) {
        if self.engine.is_some() {
            self.log(Input::Look);
            self.driver.look_again(out);
        }
    }

    pub(super) fn options(&self) -> &Options {
        self.driver.options()
    }

    pub(super) fn options_value(&self) -> Value {
        let mut options = serde_json::to_value(self.driver.options()).unwrap_or_default();
        // What the person chose, for a chat whose engine has not started.
        for (key, chosen) in [
            ("model", &self.record.model),
            ("effort", &self.record.effort),
            ("mode", &self.record.mode),
        ] {
            if options[key].is_null()
                && let Some(value) = chosen
            {
                options[key] = value.clone().into();
            }
        }
        options["modes"] = self.modes().into();
        // Long, and the same in every line that says the options: a client reads it once, by `chat_commands`.
        if let Some(o) = options.as_object_mut() {
            let listed = o.remove("listed").is_some();
            let (commands, servers) = (o.remove("commands"), o.remove("servers"));
            if commands.is_some() || servers.is_some() {
                let whole = json!([commands, servers]);
                o.insert("menu".into(), mark(&whole, listed).into());
            }
        }
        // hostd's own yes, not a mode of the engine: that one is in the mode that asks, or in a plan it began.
        if self.bypasses() && options["mode"] != "plan" {
            options["mode"] = BYPASS.into();
        }
        options
    }
}

/// What a client compares to know that the list is another one.
fn mark(commands: &Value, listed: bool) -> String {
    hex::encode(&Sha256::digest(format!("{listed}{commands}").as_bytes())[..6])
}

fn some(v: &Value) -> Option<String> {
    let text = v.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn each(list: &Value) -> impl Iterator<Item = (String, &Value)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some((some(&c["name"])?, c)))
}

fn aliases(c: &Value) -> Vec<String> {
    let all = c["aliases"].as_array().into_iter().flatten();
    all.filter_map(some).collect()
}

/// `figma:figma-use` came with `figma`; its name says so already.
fn owner(name: &str) -> Option<String> {
    let (owner, _) = name.split_once(':')?;
    Some(owner.to_string())
}

/// claude's `commands` (`initialize`). It writes a skill and a custom command alike: both are a skill here.
pub(crate) fn of_claude(list: &Value) -> Vec<CommandInfo> {
    each(list)
        // What Claude Code starts by itself, and what is only there to say it is gone.
        .filter(|(name, c)| {
            let gone = |d: &str| d.starts_with("(removed)");
            !name.starts_with("__") && !c["description"].as_str().is_some_and(gone)
        })
        .map(|(name, c)| {
            // Longer ones are for the model; a person is shown the short one, where there is one.
            let description = some(&c["menuDescription"]).or_else(|| some(&c["description"]));
            let (hint, aliases) = (some(&c["argumentHint"]), aliases(c));
            if let Some(prompt) = name.strip_suffix(" (MCP)") {
                return CommandInfo {
                    kind: Kind::Prompt,
                    from: owner(prompt),
                    run: Some(format!("/mcp__{}", prompt.replacen(':', "__", 1))),
                    name: prompt.into(),
                    description,
                    hint,
                    aliases,
                    ..CommandInfo::default()
                };
            }
            let own = c["builtin"] == true;
            CommandInfo {
                kind: if own { Kind::Command } else { Kind::Skill },
                from: match c["source"].as_str() {
                    _ if own => None,
                    Some("project") => Some("project".into()),
                    Some(_) => Some("yours".into()),
                    None => owner(&name),
                },
                name,
                description,
                hint,
                aliases,
                ..CommandInfo::default()
            }
        })
        .collect()
}

/// omp's `commands` (`get_available_commands` and its push).
pub(crate) fn of_omp(list: &Value) -> Vec<CommandInfo> {
    each(list)
        .map(|(name, c)| {
            // "arguments" is what omp writes when nobody said which.
            let hint = some(&c["input"]["hint"]).filter(|h| h != "arguments");
            let subs = each(&c["subcommands"]).map(|(name, s)| Sub {
                name,
                description: some(&s["description"]),
                hint: some(&s["usage"]),
            });
            let base = CommandInfo {
                description: some(&c["description"]),
                hint,
                aliases: aliases(c),
                subs: subs.collect(),
                ..CommandInfo::default()
            };
            match c["source"].as_str() {
                Some("skill") => CommandInfo {
                    kind: Kind::Skill,
                    run: Some(format!("/{name}")),
                    name: name.strip_prefix("skill:").unwrap_or(&name).into(),
                    midway: true,
                    ..base
                },
                Some("mcp_prompt") => CommandInfo {
                    kind: Kind::Prompt,
                    from: owner(&name),
                    name,
                    ..base
                },
                Some("custom" | "file" | "extension") => CommandInfo {
                    from: Some("yours".into()),
                    name,
                    ..base
                },
                _ => CommandInfo { name, ..base },
            }
        })
        .collect()
}

/// An ACP agent's `availableCommands`.
pub(crate) fn of_acp(list: &Value) -> Vec<CommandInfo> {
    each(list)
        .map(|(name, c)| CommandInfo {
            name,
            description: some(&c["description"]),
            hint: some(&c["input"]["hint"]),
            ..CommandInfo::default()
        })
        .collect()
}

/// codex's `skills/list` of one folder, after the commands its driver sends as requests: codex lists none.
pub(crate) fn of_codex(answer: &Value) -> Vec<CommandInfo> {
    let own =
        [("compact", None), ("review", Some("[instructions]"))].map(|(name, hint)| CommandInfo {
            name: name.into(),
            hint: hint.map(Into::into),
            ..CommandInfo::default()
        });
    let folders = answer["data"].as_array().into_iter().flatten();
    let skills = folders
        .flat_map(|f| each(&f["skills"]))
        .filter(|(_, s)| s["enabled"] != false)
        .map(|(name, s)| CommandInfo {
            kind: Kind::Skill,
            description: some(&s["description"]),
            from: match s["scope"].as_str() {
                _ if name.contains(':') => owner(&name),
                Some("repo") => Some("project".into()),
                Some("user") => Some("yours".into()),
                _ => None,
            },
            run: Some(format!("${name}")),
            midway: true,
            name,
            ..CommandInfo::default()
        });
    own.into_iter().chain(skills).collect()
}
