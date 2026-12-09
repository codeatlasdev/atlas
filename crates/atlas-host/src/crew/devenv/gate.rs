//! The profile's gate, run by hostd through the machine-wide heavy queue (`atlas run --heavy`), so the exit code in a
//! task's review is the one the server saw and not one the agent reports.
//!
//! The agent asks for it with the `gate` tool (`crew::mcp`). hostd runs the profile's `gate` command in the task's
//! work tree as the crewmate's own user (when it has one), in the environment of its task (its secrets and its port
//! offset, so an end-to-end gate reaches the services of its own work tree), waits in the queue like every build of
//! the machine, and answers with the exit code and the tail of the output. A gate that already starts with
//! `atlas run` (the repository's own `atlas run --heavy -- bun run check`) is not wrapped twice. The run is
//! recorded on the task's entry, and the review shows the last one ([`super::Entry::gate_run`]).

use serde_json::{Value, json};

use super::atlas_exe;
use crate::crew::engine::TurnCancel;
use crate::crew::engine::launch::{Cmd, output};
use crate::crew::runner::isolation::Ctx;
use crate::crew::store::review::ReviewGate;
use crate::server::Hub;

/// How much of the gate's output the agent is told (the end, where a failing check says why).
const TAIL: usize = 6000;

/// The command line hostd runs for `gate`: `(program, args)`, and whether it goes through the heavy queue.
pub(crate) fn command_line(gate: &str, label: &str) -> (String, Vec<String>, bool) {
    if gate.trim_start().starts_with("atlas run ") {
        return ("sh".into(), vec!["-c".into(), gate.into()], false);
    }
    (
        atlas_exe(),
        ["run", "--heavy", "--label", label, "--", "sh", "-c", gate]
            .map(String::from)
            .to_vec(),
        true,
    )
}

/// The end of `text`, on a character boundary.
fn tail(text: &str) -> &str {
    let start = text.len().saturating_sub(TAIL);
    let start = (start..=text.len())
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0);
    &text[start..]
}

/// Run the gate of `task_id` (a task of `crewmate_id`): `{command, exit_code, passed, heavy, output}`.
pub(crate) async fn run(hub: &Hub, crewmate_id: &str, task_id: &str) -> Result<Value, String> {
    let Some(entry) = hub
        .crew
        .devenv
        .entry(task_id)
        .filter(|e| e.crewmate_id == crewmate_id)
    else {
        return Err(format!(
            "gate: this task has no project profile ({}) to take a gate from",
            crate::crew::profile::PATH
        ));
    };
    let Some(gate) = entry.gate.clone() else {
        return Err(format!(
            "gate: the project profile ({}) names no gate command",
            crate::crew::profile::PATH
        ));
    };
    let name = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map(|c| c.name)
        .unwrap_or_default();
    let label = format!("crew {name} {task_id}");
    let (program, args, heavy) = command_line(&gate, &label);
    let mut cmd = Cmd::new(&program, &entry.work);
    cmd.args(args);
    // What the task's own commands run with: the crewmate's secrets and the task's port offset.
    for (k, v) in hub.crew.store.secret_env(crewmate_id) {
        cmd.env(k, v);
    }
    for (k, v) in hub.crew.devenv.env(task_id) {
        cmd.env(k, v);
    }
    let cancel = hub
        .crew
        .turn_cancels
        .lock()
        .get(task_id)
        .cloned()
        .unwrap_or_else(TurnCancel::new);
    let out = output(&Ctx::of(hub, crewmate_id).exec(), cmd, &cancel, "gate").await?;
    let run = ReviewGate {
        command: gate,
        exit_code: out.code,
        ran_at: crate::crew::now_s(),
        heavy,
    };
    hub.crew.devenv.set_gate_run(hub, task_id, run.clone());
    hub.crew.audit.record(
        Some(crewmate_id),
        "gate_run",
        json!({"task_id": task_id, "command": run.command, "exit_code": run.exit_code, "heavy": heavy}),
    );
    let text = format!("{}{}", out.stdout, out.stderr);
    Ok(json!({
        "command": run.command,
        "exit_code": run.exit_code,
        "passed": run.exit_code == Some(0),
        "heavy": heavy,
        "output": tail(&text),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The queue is what keeps five gates from starting at once; a gate that already asks for it is left as written.
    #[test]
    fn a_gate_goes_through_the_heavy_queue_once() {
        let (_, args, heavy) = command_line("bun run check", "crew x");
        assert!(heavy);
        assert_eq!(
            args,
            [
                "run",
                "--heavy",
                "--label",
                "crew x",
                "--",
                "sh",
                "-c",
                "bun run check"
            ]
        );
        let (program, args, heavy) = command_line("atlas run --heavy -- bun run check", "l");
        assert!(!heavy);
        assert_eq!(
            (program.as_str(), args),
            (
                "sh",
                vec!["-c".into(), "atlas run --heavy -- bun run check".into()]
            )
        );
    }

    #[test]
    fn the_output_the_agent_reads_is_the_end_of_it() {
        let text = format!("{}é{}", "x".repeat(TAIL), "FAILED");
        let t = tail(&text);
        assert!(t.ends_with("FAILED") && t.len() <= TAIL + 1, "{}", t.len());
    }
}
