//! `machine_why`: who is using the computer, and what of it Atlas can stop (#1463). The report is
//! `atlas_core::machine::why`, the same one `atlas machine why` prints.

use std::sync::Arc;

use atlas_core::hygiene::{Kind, Registry, Root};
use atlas_core::machine::{self, Short, why::Group};
use serde::Serialize;
use serde_json::json;

use crate::host::{HostHub, LOCAL};

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Stop {
    Terminal { pty: String },
    Service { project_id: String, service: String },
}

/// What an owner is, for the view's colour and icon.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// A coding agent or a terminal and all it runs.
    Agent,
    /// A service of a project.
    Service,
    /// Atlas itself.
    Atlas,
    /// Any other program.
    App,
}

#[derive(Debug, Serialize)]
pub struct Owner {
    kind: What,
    name: String,
    project: Option<String>,
    outside: bool,
    suspected: bool,
    mem: u64,
    cpu: f64,
    stop: Option<Stop>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    short: Option<&'static str>,
    /// Between calm and overloaded.
    busy: bool,
    /// The load `short` and `busy` are judged on, against `cores`.
    load: Option<f64>,
    cores: usize,
    /// The system says how pressed it is or how much memory is free.
    known: bool,
    owners: Vec<Owner>,
}

/// How to stop `group`, only when a record says Atlas started it: a terminal of the local host, or a service of a
/// project of the registry. A guess, something outside Atlas and every other kind have no Stop.
fn stop_for(
    group: &Group,
    roots: &[Root],
    ptys: &[(String, u32)],
    projects: &[(String, String)],
) -> Option<Stop> {
    let session = group.session.as_deref().filter(|_| !group.suspected)?;
    let root = roots.iter().find(|r| r.session == session)?;
    match root.kind {
        Kind::Terminal => ptys
            .iter()
            .find(|(_, pid)| *pid == root.pid)
            .map(|(pty, _)| Stop::Terminal { pty: pty.clone() }),
        Kind::Service => {
            let dir = root.project.as_deref()?;
            projects
                .iter()
                .find(|(_, folder)| folder == dir)
                .map(|(id, _)| Stop::Service {
                    project_id: id.clone(),
                    service: root.label.clone(),
                })
        }
        Kind::Agent | Kind::Browser | Kind::Other => None,
    }
}

fn what(group: &Group, roots: &[Root]) -> What {
    match group.session.as_deref() {
        _ if group.atlas => What::Atlas,
        Some(id) => match roots.iter().find(|r| r.session == id).map(|r| r.kind) {
            Some(Kind::Service) => What::Service,
            _ => What::Agent,
        },
        // An agent started outside Atlas has the pid a person ends; an app has none.
        None if group.pid.is_some() => What::Agent,
        None => What::App,
    }
}

fn report(
    why: machine::Why,
    roots: &[Root],
    ptys: &[(String, u32)],
    projects: &[(String, String)],
) -> Report {
    Report {
        short: why.facts.short_of().map(|s| match s {
            Short::Memory => "memory",
            Short::Load => "load",
        }),
        busy: why.facts.busy(),
        load: why.facts.judged_load(),
        cores: why.facts.cores,
        known: why.facts.pressure.is_some() || why.facts.mem_available_pct.is_some(),
        owners: why
            .groups
            .into_iter()
            .map(|g| Owner {
                stop: stop_for(&g, roots, ptys, projects),
                kind: what(&g, roots),
                outside: g.session.is_none() && !g.atlas,
                name: g.name,
                project: g.project,
                suspected: g.suspected,
                mem: g.mem,
                cpu: g.cpu,
            })
            .collect(),
    }
}

/// Reads the process table and a few files: off the async runtime.
#[tauri::command]
pub async fn machine_why(hub: tauri::State<'_, Arc<HostHub>>) -> Result<Report, String> {
    let list = match hub.client(LOCAL).await {
        Ok(c) => c.call("pty_list", json!({})).await.unwrap_or(json!({})),
        Err(_) => json!({}),
    };
    let ptys: Vec<(String, u32)> = list["ptys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["exited"].is_null())
        .filter_map(|p| Some((p["pty"].as_str()?.to_string(), p["pid"].as_u64()? as u32)))
        .collect();
    tauri::async_runtime::spawn_blocking(move || {
        let projects: Vec<(String, String)> = crate::registry::load()
            .unwrap_or_default()
            .into_iter()
            .filter(|e| !e.is_remote())
            .map(|e| (e.id, e.root))
            .collect();
        report(machine::why(), &Registry::open().roots(), &ptys, &projects)
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "machine_why_tests.rs"]
mod tests;
