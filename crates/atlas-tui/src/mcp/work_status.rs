//! `atlas_work_status`: the document of `atlas work status --json`, printed by that very command, since only the CLI can
//! ask hostd for the agents (hostd is above this crate).

use std::path::Path;

use super::tools::ToolResult;

pub(super) async fn status(root: &Path) -> ToolResult {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(exe);
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args(["work", "status", "--json"])
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("cannot run atlas: {e}"))?;
    let printed = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(printed)
    } else if printed.is_empty() {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    } else {
        Err(printed)
    }
}
