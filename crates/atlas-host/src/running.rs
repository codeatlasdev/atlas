//! `running_list`: what this hostd keeps running, one row per terminal and per chat engine, with what each costs the
//! computer. The app's Machine drawer and `atlas machine sessions` show the same rows.

use std::collections::HashMap;
use std::sync::Arc;

use atlas_core::machine::why::Sample;
use serde_json::{Value, json};

use crate::server::Hub;

/// Memory and processor of `pid` and everything it started.
struct Tree<'a> {
    by_pid: HashMap<u32, &'a Sample>,
    children: HashMap<u32, Vec<u32>>,
}

impl<'a> Tree<'a> {
    fn new(samples: &'a [Sample]) -> Self {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for s in samples {
            children.entry(s.ppid).or_default().push(s.pid);
        }
        Self {
            by_pid: samples.iter().map(|s| (s.pid, s)).collect(),
            children,
        }
    }

    /// `(bytes, percent of one core, start in Unix seconds)`; nothing when the process is not there.
    fn cost(&self, pid: u32) -> Option<(u64, f64, u64)> {
        let root = self.by_pid.get(&pid)?;
        let (mut mem, mut cpu, mut left) = (0, 0.0, vec![pid]);
        // A reused pid could close a circle: no process is counted twice.
        let mut seen = std::collections::HashSet::new();
        while let Some(pid) = left.pop() {
            if !seen.insert(pid) {
                continue;
            }
            if let Some(s) = self.by_pid.get(&pid) {
                mem += s.mem;
                cpu += s.cpu;
            }
            left.extend(self.children.get(&pid).into_iter().flatten());
        }
        Some((mem, cpu, root.start))
    }
}

/// A row before its cost is known.
pub(crate) struct Row {
    pub pid: Option<u32>,
    pub view: Value,
}

fn with_costs(rows: Vec<Row>, samples: &[Sample]) -> Vec<Value> {
    let tree = Tree::new(samples);
    let mut out: Vec<Value> = rows
        .into_iter()
        .map(|mut row| {
            if let Some((mem, cpu, start)) = row.pid.and_then(|p| tree.cost(p)) {
                row.view["mem"] = mem.into();
                row.view["cpu"] = cpu.into();
                if start > 0 {
                    row.view["started_ms"] = (start * 1000).into();
                }
            }
            row.view
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v["mem"].as_u64().unwrap_or(0)));
    out
}

fn terminals(hub: &Hub) -> Vec<Row> {
    let live = hub.agents.live();
    let states: HashMap<&str, &crate::agents::AgentStatus> = live
        .iter()
        .map(|(pane, status)| (pane.as_str(), status))
        .collect();
    hub.sessions
        .lock()
        .values()
        .filter(|s| s.exited().is_none())
        .filter_map(|s| {
            let pane = s.meta.scope.pane_key.as_deref();
            // A crewmate's terminal is the crewmate's.
            if pane.is_some_and(|p| hub.hides_pane(p)) {
                return None;
            }
            let summary = s.summary();
            let status = pane.and_then(|p| states.get(p)).filter(|_| !s.at_prompt());
            let mut view = json!({
                "kind": "terminal",
                "id": summary["pty"],
                "cwd": summary["cwd"],
                "project": crate::folders::project_of(s.meta.cwd.as_ref()),
                "argv": summary["argv"],
                "title": summary["title"],
                "state": status.map_or_else(|| json!("running"), |s| json!(s.state)),
                "started_ms": s.meta.started_ms(),
                "can_suspend": false,
            });
            if let Some(pane) = pane {
                view["pane"] = pane.into();
            }
            Some(Row {
                pid: summary["pid"].as_u64().map(|p| p as u32),
                view,
            })
        })
        .collect()
}

pub(crate) async fn list(hub: &Arc<Hub>) -> Result<Value, String> {
    let hub = hub.clone();
    // Reads the process table and git's files: off the runtime.
    tokio::task::spawn_blocking(move || {
        let mut rows = terminals(&hub);
        rows.extend(crate::chat::running(&hub));
        json!({ "running": with_costs(rows, &atlas_core::machine::sample::samples()) })
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pid: u32, ppid: u32, mem: u64, cpu: f64) -> Sample {
        Sample {
            pid,
            ppid,
            mem,
            cpu,
            start: 100 + u64::from(pid),
            ..Sample::default()
        }
    }

    #[test]
    fn a_row_costs_all_that_its_program_started_and_the_heaviest_comes_first() {
        let row = |pid, id: &str| Row {
            pid,
            view: json!({ "id": id }),
        };
        // 10 → 11 → 12, and 20 alone; 30 is gone.
        let samples = [
            sample(10, 1, 5, 1.0),
            sample(11, 10, 7, 2.0),
            sample(12, 11, 11, 3.0),
            sample(20, 1, 100, 0.5),
        ];
        let out = with_costs(
            vec![
                row(Some(10), "tree"),
                row(Some(20), "one"),
                row(Some(30), "gone"),
            ],
            &samples,
        );
        assert_eq!(
            out,
            [
                json!({"id": "one", "mem": 100, "cpu": 0.5, "started_ms": 120_000}),
                json!({"id": "tree", "mem": 23, "cpu": 6.0, "started_ms": 110_000}),
                json!({"id": "gone"}),
            ]
        );
    }
}
