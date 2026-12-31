//! The MCP servers a chat's engine has, for `@`: each with how it stands where the engine says so, in one shape whatever
//! the engine. An engine that does not say (omp) is read from the files it is configured by: names, and no state.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::adapter::Adapter;
use super::driver::text;
use super::menu::{CommandInfo, Kind};
use super::trust::Source;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    On,
    Starting,
    /// It waits for the person to sign in, in the engine's own terminal.
    SignIn,
    Failed,
    Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Server {
    pub name: String,
    /// None: this engine does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    /// Why it failed, in the engine's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<usize>,
}

fn why(v: &Value) -> Option<String> {
    let line = v.as_str()?.lines().next()?.trim();
    (!line.is_empty()).then(|| line.chars().take(200).collect())
}

/// claude's `mcp_status`, or the shorter `mcp_servers` of each `init`; `before`: what the short one leaves out.
pub(crate) fn of_claude(list: &Value, before: &[Server]) -> Vec<Server> {
    let all = list.as_array().into_iter().flatten();
    all.filter_map(|s| {
        let name = s["name"].as_str()?.to_string();
        let known = before.iter().find(|b| b.name == name);
        let state = match text(&s["status"]) {
            "connected" => State::On,
            "pending" => State::Starting,
            "needs-auth" => State::SignIn,
            "disabled" => State::Off,
            _ => State::Failed,
        };
        let same = known.filter(|b| b.state == Some(state));
        Some(Server {
            state: Some(state),
            why: why(&s["error"]).or_else(|| same?.why.clone()),
            tools: s["tools"]
                .as_array()
                .map(Vec::len)
                .or_else(|| known?.tools)
                .filter(|_| state == State::On),
            name,
        })
    })
    .collect()
}

/// codex's `mcpServerStatus/list`.
pub(crate) fn of_codex(answer: &Value) -> Vec<Server> {
    let all = answer["data"].as_array().into_iter().flatten();
    all.filter_map(|s| {
        let failed = why(&s["toolsError"]);
        let state = match text(&s["runtimeStatus"]) {
            "disabled" => State::Off,
            "authenticationRequired" => State::SignIn,
            _ if s["authStatus"] == "notLoggedIn" => State::SignIn,
            "failed" | "cancelled" => State::Failed,
            _ if failed.is_some() => State::Failed,
            "starting" => State::Starting,
            _ => State::On,
        };
        Some(Server {
            name: s["name"].as_str()?.to_string(),
            state: Some(state),
            why: failed.filter(|_| state == State::Failed),
            tools: s["tools"]
                .as_object()
                .map(serde_json::Map::len)
                .filter(|_| state == State::On),
        })
    })
    .collect()
}

/// codex's `mcpServer/startupStatus/updated`, of a server already listed. `false`: nothing changed.
pub(crate) fn told_by_codex(servers: &mut [Server], p: &Value) -> bool {
    let named = |s: &&mut Server| Some(s.name.as_str()) == p["name"].as_str();
    let Some(server) = servers.iter_mut().find(named) else {
        return false;
    };
    let state = match text(&p["status"]) {
        "ready" => State::On,
        "starting" => State::Starting,
        _ if p["failureReason"] == "reauthenticationRequired" => State::SignIn,
        _ => State::Failed,
    };
    let was = server.clone();
    server.state = Some(state);
    server.why = why(&p["error"]).filter(|_| state == State::Failed);
    server.tools = server.tools.filter(|_| state == State::On);
    *server != was
}

/// The names in the files `adapter` is configured by, and of the servers whose prompts it lists.
pub(super) fn written(
    adapter: &dyn Adapter,
    home: &Path,
    cwd: &Path,
    commands: &[CommandInfo],
) -> Vec<Server> {
    let mut names: BTreeSet<String> = commands
        .iter()
        .filter(|c| c.kind == Kind::Prompt)
        .filter_map(|c| c.from.clone())
        .collect();
    let of_folder = adapter.loads().iter().filter_map(|s| match s {
        Source::McpJson(file) => Some(cwd.join(file)),
        _ => None,
    });
    for file in adapter
        .servers_file()
        .map(|f| home.join(f))
        .into_iter()
        .chain(of_folder)
    {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let said: Value = serde_json::from_str(&text).unwrap_or_default();
        let servers = said["mcpServers"].as_object().into_iter().flatten();
        names.extend(
            servers
                .filter(|(_, s)| s["enabled"] != false)
                .map(|(name, _)| name.clone()),
        );
    }
    names
        .into_iter()
        .map(|name| Server {
            name,
            state: None,
            why: None,
            tools: None,
        })
        .collect()
}
