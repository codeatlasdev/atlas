//! The deploy tests (`e2e/`) against the standalone binary; `atlas-cli/tests/deploy.rs` runs the same ones against
//! `atlas deploy`.
#![cfg(target_os = "linux")]

/// How this binary names itself in what it tells the person to run next.
const COMMAND: &str = "atlas-deploy";

fn deploy_command() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_atlas-deploy"))
}

mod e2e;
