//! The capability registry (R7, #704): what a crewmate may use besides what the engine brings. Design:
//! `docs/architecture/crew-autonomous-organizations/capabilities.md`.
//!
//! Two kinds of file under `<hostd dir>/capabilities/`, never a key of `crew.json`, `crewmate.json` or a policy file
//! (a rolled-back hostd rewrites those and drops what it does not know; it never looks here):
//!
//! ```text
//! capabilities/servers/<name>.json     one external MCP server's definition        ([`server`])
//! capabilities/crew.json               grants for every crewmate                    ([`grant`])
//! capabilities/projects/<key>.json     grants for the crewmates of one repository
//! capabilities/teams/<team id>.json    grants for the members of a team (R1's `team_of`, [`scope`])
//! capabilities/crewmates/<id>.json     grants for one crewmate
//! ```
//!
//! **Enforcement is in hostd, in three places; the tool list is a view.** The MCP process runs as the crewmate and
//! holds its hook token, so it can post a route without calling the tool:
//!
//! 1. [`guard`], at the top of `route_crew`: a revoked tool of hostd's own server is refused at its route;
//! 2. [`verdict`], between the rails and the policy in `approval::classify_pane`: a call of a tool of an external
//!    server that is not registered, not granted or not available is denied in every mode, and a call that acts outside
//!    the work tree is held for a task that is not the owner's;
//! 3. [`render`]: the engine is handed only the servers the crewmate is granted (and only an engine whose every call
//!    reaches `decide`: [`crate::crew::engine::can_ask`]).
//!
//! A task that received a result of an external server is tainted ([`note_external_call`]) unless the owner marked the
//! server `trusted_output`: what a server returns is text somebody else may have written.

pub(crate) mod grant;
pub(crate) mod names;
pub(crate) mod scope;
pub(crate) mod server;
pub(crate) mod store;

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

use crate::crew::approval::Call;
use crate::crew::engine::McpServer;
use crate::crew::journal::Class as JournalClass;
use crate::crew::journal::classify::Kind;
use crate::crew::policy::{Effect, Hit, Origin};
use crate::crew::store::{CrewStore, Crewmate, Task};
use crate::server::Hub;
pub(crate) use grant::{Decision, Target};
pub(crate) use store::{CapabilityStore, Loaded};

/// The folder of the registry under the hostd dir.
pub(crate) const DIR: &str = "capabilities";
/// The name of hostd's own MCP server.
pub(crate) const OWN: &str = "atlas";
/// The tools no grant can take away: claude's permission channel, the way a crewmate reaches a person, and the one
/// that says what the crewmate has.
pub(crate) const CORE: [&str; 3] = ["approve", "ask_user", "my_capabilities"];

/// One tool of hostd's own server, as the registry knows it.
pub(crate) struct Builtin {
    pub name: &'static str,
    /// What a client groups it under.
    pub group: &'static str,
}

/// Every tool of hostd's own MCP server (`crew::mcp`): a test keeps this list and `tools/list` the same.
pub(crate) const BUILTIN: [Builtin; 26] = [
    Builtin {
        name: "approve",
        group: "approval",
    },
    Builtin {
        name: "ask_user",
        group: "ask",
    },
    Builtin {
        name: "my_capabilities",
        group: "capabilities",
    },
    Builtin {
        name: "set_profile",
        group: "profile",
    },
    Builtin {
        name: "capture",
        group: "ui",
    },
    Builtin {
        name: "locate",
        group: "ui",
    },
    Builtin {
        name: "ui_gate",
        group: "ui",
    },
    Builtin {
        name: "set_ui",
        group: "ui",
    },
    Builtin {
        name: "delegate",
        group: "delegation",
    },
    Builtin {
        name: "task_status",
        group: "delegation",
    },
    Builtin {
        name: "my_tasks",
        group: "delegation",
    },
    Builtin {
        name: "atlas_status",
        group: "project",
    },
    Builtin {
        name: "atlas_start_service",
        group: "project",
    },
    Builtin {
        name: "atlas_stop_service",
        group: "project",
    },
    Builtin {
        name: "atlas_logs",
        group: "project",
    },
    Builtin {
        name: "atlas_logs_search",
        group: "project",
    },
    Builtin {
        name: "atlas_wait_ready",
        group: "project",
    },
    Builtin {
        name: "atlas_url",
        group: "project",
    },
    Builtin {
        name: "gate",
        group: "gate",
    },
    Builtin {
        name: "atlas_agents",
        group: "agents",
    },
    Builtin {
        name: "atlas_agent_send",
        group: "agents",
    },
    Builtin {
        name: "atlas_channels",
        group: "agents",
    },
    Builtin {
        name: "atlas_channel_read",
        group: "agents",
    },
    Builtin {
        name: "atlas_channel_send",
        group: "agents",
    },
    Builtin {
        name: "atlas_channel_create",
        group: "agents",
    },
    Builtin {
        name: "atlas_channel_leave",
        group: "agents",
    },
];

/// The tool of hostd's own server that the agent route `sub` serves, or `None` for a route that is not one of its tools
/// (`ask` is core, `git_credential` is the git helper's, `capabilities` is `my_capabilities`'s and `tools/list`'s).
pub(crate) fn route_tool(sub: &str, body: &Value) -> Option<String> {
    match sub {
        "set_profile"
        | "capture"
        | "locate"
        | "ui_gate"
        | "set_ui"
        | "delegate"
        | "task_status"
        | "my_tasks"
        | "gate"
        | "atlas_agents"
        | "atlas_agent_send"
        | "atlas_channels"
        | "atlas_channel_read"
        | "atlas_channel_send"
        | "atlas_channel_create"
        | "atlas_channel_leave" => Some(sub.to_string()),
        "dev" => Some(body["tool"].as_str().unwrap_or_default().to_string()),
        _ => None,
    }
}

fn engine_of(c: &Crewmate) -> &str {
    c.engine
        .as_ref()
        .map_or(c.agent.as_str(), |e| e.kind.as_str())
}

fn builtin_decision(files: &[(&'static str, Loaded<grant::File>)], name: &str) -> Decision {
    if CORE.contains(&name) {
        return Decision::Granted { scope: None };
    }
    grant::decide(files, Target::Builtin(name))
}

// ── the route guard ─────────────────────────────────────────────────────────

/// The refusal of the route `sub` for crewmate `crewmate_id`, or `None` when it may go on. One call at the top of
/// `route_crew`: the route a tool is served by, not the tool's own code, so an agent that posts it with its token
/// meets the same answer as one that calls the tool.
pub(crate) fn guard(
    hub: &Hub,
    crewmate_id: &str,
    sub: &str,
    body: &Value,
) -> Option<(&'static str, String)> {
    let tool = route_tool(sub, body)?;
    let c = hub.crew.store.load_crewmate(crewmate_id).ok()?;
    let files = scope::files(&hub.crew.capabilities, &hub.crew.store, &c);
    let (code, text, scope_name) = match builtin_decision(&files, &tool) {
        Decision::Granted { .. } => return None,
        Decision::Denied { scope, reason, id } => (
            "revoked",
            format!(
                "{tool} is not available to you: the {scope} grants refuse it (entry {id}{}). Ask the owner with ask_user if you need it.",
                reason
                    .as_deref()
                    .map(|r| format!(": {r}"))
                    .unwrap_or_default()
            ),
            Some(scope),
        ),
        Decision::Unreadable(e) => (
            "unreadable",
            format!(
                "{tool} is not available to you while a capability file cannot be read ({e}). Tell the owner with ask_user."
            ),
            None,
        ),
        Decision::NotGranted => return None,
    };
    hub.crew.audit.record(
        Some(crewmate_id),
        "capability_denied",
        json!({"tool": tool, "code": code, "scope": scope_name, "via": "route"}),
    );
    Some((
        "403 Forbidden",
        json!({"error": text, "code": format!("crew.capability.{code}")}).to_string(),
    ))
}

// ── the call verdict ────────────────────────────────────────────────────────

fn refuse(id: &'static str, label: &str, reason: String) -> Hit {
    Hit {
        id: id.into(),
        label: label.into(),
        reason,
        effect: Effect::Deny,
        scope: "capability",
        conditions: vec![],
    }
}

/// What the registry says of a call of a tool of an external server, for a task of `task`'s origin: a deny (not
/// registered, not granted, not available), a hold (it acts outside the work tree and the task is not the owner's), or
/// `None` (the mode, the task grants and a person decide, as for any tool). A call that is not one of an external
/// server's is `None` too.
pub(crate) fn verdict(hub: &Hub, c: &Crewmate, task: Option<&Task>, call: &Call) -> Option<Hit> {
    let engine = engine_of(c);
    if !names::is_mcp(call.tool) {
        return None;
    }
    let caps = &hub.crew.capabilities;
    let registered = if names::sanitizes(engine) {
        caps.server_names()
    } else {
        vec![]
    };
    match names::parse(engine, call.tool, &registered) {
        names::Called::NotMcp | names::Called::Own => None,
        names::Called::Unknown => Some(refuse(
            "capability.unregistered",
            "An MCP tool of a server hostd does not know",
            format!(
                "{} names no MCP server registered on this crew server; the owner adds servers, and you can ask for one with ask_user",
                call.tool
            ),
        )),
        names::Called::External { server, tool } => external(hub, c, task, &server, &tool),
    }
}

fn external(
    hub: &Hub,
    c: &Crewmate,
    task: Option<&Task>,
    server_name: &str,
    reported: &str,
) -> Option<Hit> {
    let caps = &hub.crew.capabilities;
    let def = match caps.server(server_name) {
        Loaded::Ok(d) => d,
        Loaded::Missing => {
            return Some(refuse(
                "capability.unregistered",
                "An MCP server nobody registered",
                format!(
                    "the MCP server {server_name} is not registered on this crew server; the owner adds servers, and you can ask for one with ask_user"
                ),
            ));
        }
        Loaded::Unreadable(e) => {
            return Some(refuse(
                "capability.unavailable",
                "An MCP server's definition cannot be used",
                format!(
                    "the definition of the MCP server {server_name} cannot be used ({e}); tell the owner with ask_user"
                ),
            ));
        }
    };
    let tool = def.tool_named(reported);
    let files = scope::files(caps, &hub.crew.store, c);
    match grant::decide(
        &files,
        Target::External {
            server: server_name,
            tool: Some(&tool),
        },
    ) {
        Decision::Granted { .. } => {}
        Decision::Denied { scope, reason, id } => {
            return Some(refuse(
                "capability.not-granted",
                "A tool of an MCP server is not granted",
                format!(
                    "{server_name}.{tool} is refused by the {scope} grants (entry {id}{}); ask the owner with ask_user",
                    reason.map(|r| format!(": {r}")).unwrap_or_default()
                ),
            ));
        }
        Decision::NotGranted => {
            return Some(refuse(
                "capability.not-granted",
                "A tool of an MCP server is not granted",
                format!(
                    "{server_name}.{tool} is not granted to you: no grant names this server; ask the owner with ask_user"
                ),
            ));
        }
        Decision::Unreadable(e) => {
            return Some(refuse(
                "capability.not-granted",
                "A capability file cannot be read",
                format!(
                    "a capability file cannot be read ({e}), so {server_name}.{tool} is refused until the owner repairs it; tell the owner with ask_user"
                ),
            ));
        }
    }
    let unattended = matches!(
        task.map_or(Origin::Owner, Task::origin),
        Origin::Automatic | Origin::Delegated | Origin::Stranger
    );
    (unattended && def.class_of(&tool) == server::Class::External).then(|| Hit {
        id: "capability.external-hold".into(),
        label: "A call that acts outside the work tree waits for a person".into(),
        reason: format!(
            "{server_name}.{tool} acts outside your work tree and this task was not started by the owner; the owner may mark the tool `read` in the server's definition"
        ),
        effect: Effect::Hold,
        scope: "capability",
        conditions: vec![],
    })
}

/// The journal class of a call of a registered server's tool (`external` unless the owner said `read`), or `None` for
/// any other call.
pub(crate) fn kind_of(hub: &Hub, c: &Crewmate, tool: &str) -> Option<Kind> {
    if !names::is_mcp(tool) {
        return None;
    }
    let engine = engine_of(c);
    let caps = &hub.crew.capabilities;
    let registered = if names::sanitizes(engine) {
        caps.server_names()
    } else {
        vec![]
    };
    let names::Called::External { server, tool } = names::parse(engine, tool, &registered) else {
        return None;
    };
    let Loaded::Ok(def) = caps.server(&server) else {
        return None;
    };
    let tool = def.tool_named(&tool);
    Some(match def.class_of(&tool) {
        server::Class::Read => Kind {
            class: JournalClass::Read,
            action: None,
            summary: None,
        },
        server::Class::External => Kind {
            class: JournalClass::External,
            action: Some(crate::crew::journal::classify::MCP),
            summary: Some(crate::engine_events::summarize(&format!("{server}.{tool}"))),
        },
    })
}

/// A call of an external server's tool was allowed to run: the task is about to receive what the server answers, which
/// somebody else may have written. Taint it (`Task::untrusted`: every later call waits for a person, and what it
/// starts inherits the taint) unless the owner vouched for the server (`trusted_output`). Called once a call of
/// `pane` is decided `allow`.
/// The external server of an MCP `tool` as `crewmate_id`'s engine reports it (`mcp__<server>__<tool>`, omp's
/// `mcp__<server>_<tool>`), by the name it is registered under. `None` for any other tool and hostd's own.
pub(crate) fn external_server(hub: &Hub, crewmate_id: &str, tool: &str) -> Option<String> {
    if !names::is_mcp(tool) {
        return None;
    }
    let c = hub.crew.store.load_crewmate(crewmate_id).ok()?;
    let engine = engine_of(&c);
    let registered = if names::sanitizes(engine) {
        hub.crew.capabilities.server_names()
    } else {
        vec![]
    };
    match names::parse(engine, tool, &registered) {
        names::Called::External { server, .. } => Some(server),
        _ => None,
    }
}

pub(crate) fn note_external_call(hub: &Hub, pane: &str, tool: &str) {
    let Some(crewmate_id) = crate::crew::pane::crewmate_id(pane) else {
        return;
    };
    let Some(server) = external_server(hub, crewmate_id, tool) else {
        return;
    };
    let caps = &hub.crew.capabilities;
    // A server nobody can read the definition of is not trusted.
    let trusted = matches!(caps.server(&server), Loaded::Ok(d) if d.trusted_output);
    if trusted {
        return;
    }
    let Some(task_id) = crate::crew::pane::task_id(pane, crewmate_id) else {
        return;
    };
    taint(hub, crewmate_id, task_id, &server);
}

/// Mark the task as one that read text somebody else may have written (`Task::untrusted`), once, and say so.
pub(crate) fn taint(hub: &Hub, crewmate_id: &str, task_id: &str, server: &str) {
    let changed = hub
        .crew
        .store
        .update_task(crewmate_id, task_id, |t| {
            if t.run.taint.is_some() || t.no_auto {
                return Ok(false);
            }
            t.run.taint = Some(crate::crew::store::Taint::mcp());
            Ok(true)
        })
        .ok()
        .flatten();
    if let Some((t, true)) = changed {
        hub.crew.audit.record(
            Some(crewmate_id),
            "task_tainted",
            json!({"task_id": task_id, "source": "mcp", "server": server}),
        );
        hub.broadcast_task(crewmate_id, &t);
    }
}

// ── rendering ───────────────────────────────────────────────────────────────

/// The servers an engine is handed for a crewmate, and the ones that are granted and cannot be.
#[derive(Debug, Default)]
pub(crate) struct Rendered {
    pub servers: Vec<McpServer>,
    /// `(server, code)`: `definition` (it cannot be read), `engine` (the engine's calls do not reach hostd's decision),
    /// `secret` (a secret it needs is missing or revoked for this crewmate).
    pub unavailable: Vec<(String, &'static str)>,
    /// A server in `servers` whose answers, descriptions and instructions the owner did not vouch for: the model reads
    /// them from the first turn, so the task is tainted before it starts.
    pub untrusted: bool,
}

/// What starts an external server for the engine: the crew's own atlas, `crew mcp-exec`, which rebuilds the server's
/// environment from nothing (`crew::mcp_exec`): the engine's environment holds the hook token and the crewmate's
/// secrets, and a third-party server sees neither. The definition's `env` travels as `--env` pairs.
///
/// A server that needs secrets (#991) is started one level deeper, by `atlas crew secret exec` (R8): it leases each
/// secret when the server starts (audited with the task, refused after a revoke) into the environment of the process it
/// execs, and `mcp-exec --keep NAME` lets exactly those names through to the server. The names are in the config; the
/// values are in no file and not in the engine's environment. In front of it all stands `atlas crew mcp-gate` (#1117,
/// `crew::mcp_gate`), which starts `secret exec` only for the start that is served, not for a protocol probe.
pub(crate) fn wrapped(def: &server::Server, exe: &str) -> McpServer {
    let mut args = vec!["crew".to_string(), "mcp-exec".into(), "--".into()];
    for name in &def.secrets {
        args.push("--keep".into());
        args.push(name.clone());
    }
    for (k, v) in &def.env {
        args.push("--env".into());
        args.push(format!("{k}={v}"));
    }
    args.push(def.command.clone());
    args.extend(def.args.iter().cloned());
    if !def.secrets.is_empty() {
        let mut outer = vec!["crew".to_string(), "secret".into(), "exec".into()];
        for name in &def.secrets {
            outer.push("--env".into());
            outer.push(format!("{name}={name}"));
        }
        outer.push("--".into());
        outer.push(exe.to_string());
        outer.extend(args);
        // `mcp-gate` stands in front of the lease (#1117): an engine that probes the protocol by starting the server several
        // times (omp) leases the value only for the start that is served.
        args = vec![
            "crew".to_string(),
            "mcp-gate".into(),
            "--".into(),
            exe.to_string(),
        ];
        args.extend(outer);
    }
    McpServer {
        name: def.name.clone(),
        command: exe.to_string(),
        args,
        env: BTreeMap::new(),
    }
}

/// The secrets `def` names that crewmate `crewmate_id` cannot lease now: it has none of that name (its own or its
/// group's), or the owner revoked it. Says nothing of a value.
pub(crate) fn missing_secrets(
    store: &CrewStore,
    crewmate_id: &str,
    def: &server::Server,
) -> Vec<String> {
    def.secrets
        .iter()
        .filter(|n| !store.can_lease_secret(crewmate_id, n))
        .cloned()
        .collect()
}

/// The external servers `c` is granted, in name order, and why any that is granted is not rendered. `exe` is the crew's
/// atlas ([`wrapped`]); `exclusive` says the engine can be told to load only the servers hostd names (omp's
/// `--only-mcp`, confirmed for its binary): without it a repository's own `.mcp.json` would load beside them.
pub(crate) fn render(
    caps: &CapabilityStore,
    store: &CrewStore,
    c: &Crewmate,
    exe: &str,
    exclusive: bool,
) -> Rendered {
    let files = scope::files(caps, store, c);
    let engine = engine_of(c);
    let can = crate::crew::engine::can_ask(engine) && (exclusive || !names::sanitizes(engine));
    let mut out = Rendered::default();
    for (name, loaded) in caps.servers() {
        let granted = matches!(
            grant::decide(
                &files,
                Target::External {
                    server: &name,
                    tool: None
                }
            ),
            Decision::Granted { .. }
        );
        if !granted {
            continue;
        }
        match loaded {
            Loaded::Missing => {}
            Loaded::Unreadable(_) => out.unavailable.push((name, "definition")),
            Loaded::Ok(_) if !can => out.unavailable.push((name, "engine")),
            Loaded::Ok(def) if !missing_secrets(store, &c.id, &def).is_empty() => {
                out.unavailable.push((name, "secret"));
            }
            Loaded::Ok(def) => {
                out.untrusted |= !def.trusted_output;
                out.servers.push(wrapped(&def, exe));
            }
        }
    }
    out
}

/// Tell the audit, once per task and server, of a server that was granted and not rendered.
pub(crate) fn report_unavailable(hub: &Hub, crewmate_id: &str, task_id: &str, r: &Rendered) {
    for (server, code) in &r.unavailable {
        if hub.crew.capabilities.first_report(task_id, server, code) {
            hub.crew.audit.record(
                Some(crewmate_id),
                "mcp_server_unavailable",
                json!({"task_id": task_id, "server": server, "code": code}),
            );
        }
    }
}

/// An engine said the server `server` is `status` (not `connected`) at the start of the task's turn.
pub(crate) fn report_status(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    server: &str,
    status: &str,
) {
    if server != OWN
        && hub
            .crew
            .capabilities
            .first_report(task_id, server, "not_connected")
    {
        hub.crew.audit.record(
            Some(crewmate_id),
            "mcp_server_unavailable",
            json!({"task_id": task_id, "server": server, "code": "not_connected", "status": status}),
        );
    }
}

// ── what a crewmate has ─────────────────────────────────────────────────────

/// One tool, as a client or the agent reads it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ToolView {
    pub name: String,
    pub group: &'static str,
    pub core: bool,
    pub granted: bool,
    /// Why not: `revoked` or `unreadable`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
    /// The scope that decided (`crew`, `project`, `team`, `crewmate`): the narrowest `allow`, or the `deny`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ExternalTool {
    pub name: String,
    pub class: server::Class,
    pub granted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ServerView {
    pub name: String,
    pub label: String,
    pub granted: bool,
    /// Handed to the engine at the next turn.
    pub rendered: bool,
    /// Why it is not granted or not rendered: `not_granted`, `revoked`, `unreadable`, `definition`, `engine`, `secret`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<&'static str>,
    /// The secrets it needs, by name, and whether this crewmate can lease each now.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<SecretView>,
    pub tools: Vec<ExternalTool>,
}

/// A secret a server needs: its name, never its value.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SecretView {
    pub name: String,
    pub available: bool,
}

/// What one crewmate has: every tool of hostd's own server and every registered server, with what decided.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Effective {
    pub engine: String,
    /// The crewmate's engine decides every call hostd sees, so it is given external servers.
    pub engine_supports_servers: bool,
    pub tools: Vec<ToolView>,
    pub servers: Vec<ServerView>,
}

pub(crate) fn effective(caps: &CapabilityStore, store: &CrewStore, c: &Crewmate) -> Effective {
    let files = scope::files(caps, store, c);
    let engine = engine_of(c).to_string();
    let supports = crate::crew::engine::can_ask(&engine);
    let tools = BUILTIN
        .iter()
        .map(|b| {
            let core = CORE.contains(&b.name);
            let (granted, code, scope, reason) = match builtin_decision(&files, b.name) {
                Decision::Granted { scope } => (true, None, scope, None),
                Decision::Denied { scope, reason, .. } => {
                    (false, Some("revoked"), Some(scope), reason)
                }
                Decision::Unreadable(_) => (false, Some("unreadable"), None, None),
                Decision::NotGranted => (true, None, None, None),
            };
            ToolView {
                name: b.name.to_string(),
                group: b.group,
                core,
                granted,
                code,
                scope,
                reason,
            }
        })
        .collect();
    let servers = caps
        .servers()
        .into_iter()
        .map(|(name, loaded)| {
            let server_level = grant::decide(
                &files,
                Target::External {
                    server: &name,
                    tool: None,
                },
            );
            let (granted, code, scope) = match &server_level {
                Decision::Granted { scope } => (true, None, *scope),
                Decision::Denied { scope, .. } => (false, Some("revoked"), Some(*scope)),
                Decision::NotGranted => (false, Some("not_granted"), None),
                Decision::Unreadable(_) => (false, Some("unreadable"), None),
            };
            let (label, defined) = match &loaded {
                Loaded::Ok(d) => (d.label.clone(), Some(d)),
                _ => (name.clone(), None),
            };
            let tool_list = defined
                .map(|d| {
                    d.tools
                        .iter()
                        .map(|(t, def)| {
                            let (g, c, s) = match grant::decide(
                                &files,
                                Target::External {
                                    server: &name,
                                    tool: Some(t),
                                },
                            ) {
                                Decision::Granted { scope } => (true, None, scope),
                                Decision::Denied { scope, .. } => {
                                    (false, Some("revoked"), Some(scope))
                                }
                                Decision::NotGranted => (false, Some("not_granted"), None),
                                Decision::Unreadable(_) => (false, Some("unreadable"), None),
                            };
                            ExternalTool {
                                name: t.clone(),
                                class: def.class,
                                granted: g,
                                code: c,
                                scope: s,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let missing = defined
                .map(|d| missing_secrets(store, &c.id, d))
                .unwrap_or_default();
            let secrets = defined
                .map(|d| {
                    d.secrets
                        .iter()
                        .map(|n| SecretView {
                            name: n.clone(),
                            available: !missing.contains(n),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let (rendered, code) = match (granted, defined, supports) {
                (true, Some(_), true) if !missing.is_empty() => (false, Some("secret")),
                (true, Some(_), true) => (true, code),
                (true, Some(_), false) => (false, Some("engine")),
                (true, None, _) => (false, Some("definition")),
                (false, ..) => (false, code),
            };
            ServerView {
                name,
                label,
                granted,
                rendered,
                code,
                scope,
                secrets,
                tools: tool_list,
            }
        })
        .collect();
    Effective {
        engine,
        engine_supports_servers: supports,
        tools,
        servers,
    }
}

/// What `tools/list` and `my_capabilities` read (`POST /crew/<id>/capabilities`): the names of hostd's own tools the
/// crewmate may use, why it may not use the others, and the servers it has.
pub(crate) fn agent_view(hub: &Hub, c: &Crewmate) -> Value {
    let e = effective(&hub.crew.capabilities, &hub.crew.store, c);
    let tools: Vec<&str> = e
        .tools
        .iter()
        .filter(|t| t.granted)
        .map(|t| t.name.as_str())
        .collect();
    let refused: BTreeMap<&str, Value> = e
        .tools
        .iter()
        .filter(|t| !t.granted)
        .map(|t| {
            (
                t.name.as_str(),
                json!({"code": t.code, "scope": t.scope, "reason": t.reason}),
            )
        })
        .collect();
    let servers: Vec<Value> = e
        .servers
        .iter()
        .filter(|s| s.granted)
        .map(|s| {
            json!({
                "name": s.name,
                "label": s.label,
                "available": s.rendered,
                "code": s.code,
                // Names only: the agent asks the owner for these with `ask_user`.
                "missing_secrets": s.secrets.iter().filter(|x| !x.available).map(|x| &x.name).collect::<Vec<_>>(),
                "tools": s.tools.iter().filter(|t| t.granted).map(|t| json!({"name": t.name, "class": t.class})).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "tools": tools,
        "refused": refused,
        "servers": servers,
        "engine": e.engine,
        "engine_supports_servers": e.engine_supports_servers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_of_the_mcp_server_has_a_grant_entry_and_the_core_ones_are_listed() {
        let names: Vec<&str> = BUILTIN.iter().map(|b| b.name).collect();
        for core in CORE {
            assert!(names.contains(&core), "{core}");
        }
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "a name is listed once");
    }

    #[test]
    fn a_route_names_the_tool_it_serves() {
        let none = Value::Null;
        for r in [
            "capture",
            "locate",
            "ui_gate",
            "set_ui",
            "delegate",
            "task_status",
            "my_tasks",
            "gate",
            "set_profile",
            "atlas_agents",
            "atlas_agent_send",
            "atlas_channels",
            "atlas_channel_send",
        ] {
            assert_eq!(route_tool(r, &none).as_deref(), Some(r));
        }
        assert_eq!(
            route_tool("dev", &json!({"tool": "atlas_start_service"})).as_deref(),
            Some("atlas_start_service")
        );
        for r in ["ask", "capabilities", "git_credential", "nope"] {
            assert_eq!(route_tool(r, &none), None, "{r}");
        }
    }

    // Review F4: what the engine is given for a server, run the way the engine runs it, hands the server an environment
    // with neither the hook token nor a secret, and with the definition's own variables.
    #[cfg(unix)]
    #[test]
    fn a_rendered_server_dumps_an_environment_with_no_token_and_no_secret() {
        let def: server::Server = serde_json::from_value(json!({
            "version": 1, "name": "docs", "label": "Docs", "transport": "stdio",
            "command": "/usr/bin/env", "args": [], "env": {"TEAM": "ATL"}
        }))
        .unwrap();
        let rendered = wrapped(&def, "/crew/atlas");
        assert_eq!(rendered.command, "/crew/atlas");
        assert!(rendered.env.is_empty());
        // The engine runs `<command> <args>` with its own environment, which holds the token and the secrets.
        let spec = crate::crew::mcp_exec::parse(&rendered.args[3..]).unwrap();
        let engines_env = [
            ("PATH", "/usr/bin:/bin"),
            ("ATLAS_HOOK_TOKEN", "tok-123"),
            ("ATLAS_PANE_KEY", "crew:c:t"),
            ("GITHUB_TOKEN", "gh-secret"),
            ("OPENAI_API_KEY", "sk-secret"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let out = crate::crew::mcp_exec::command(&spec, engines_env)
            .unwrap()
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        for leaked in [
            "ATLAS_",
            "tok-123",
            "gh-secret",
            "sk-secret",
            "GITHUB_TOKEN",
            "OPENAI_API_KEY",
        ] {
            assert!(
                !text.contains(leaked),
                "{leaked} reached the server: {text}"
            );
        }
        assert!(
            text.contains("TEAM=ATL") && text.contains("PATH="),
            "{text}"
        );
    }
}
