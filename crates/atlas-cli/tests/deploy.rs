//! The deploy tests of `atlas-deploy` against `atlas deploy`.
#![cfg(target_os = "linux")]

/// How this binary names itself in what it tells the person to run next.
const COMMAND: &str = "atlas deploy";

fn deploy_command() -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_atlas"));
    command.arg("deploy");
    command
}

#[path = "../../atlas-deploy/tests/e2e/mod.rs"]
mod e2e;
