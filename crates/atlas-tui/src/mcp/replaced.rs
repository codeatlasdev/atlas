//! An `atlas mcp` outlives `atlas update`: the agent keeps the process of the replaced binary, whose
//! tools no longer match the new skills and hooks.
//!
//! omp starts a new process on the next request when a stdio server exits (verified on omp 19.8.10,
//! and `mcp-runtime-lifecycle.md`), so for omp the server exits once it is idle. Claude Code and
//! Codex never respawn a stdio server: exiting would leave them without atlas, so for every other
//! client the server stays and each tool result says how to reconnect.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

/// How often an idle server looks at its binary.
pub(super) const CHECK_EVERY: Duration = Duration::from_secs(1);

/// The file this process was started from, as it was then.
pub struct Binary {
    path: PathBuf,
    stamp: Stamp,
}

type Stamp = Option<(u64, Option<SystemTime>, u64)>;

fn stamp(path: &std::path::Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some((meta.len(), meta.modified().ok(), inode))
}

impl Binary {
    /// Read at startup: afterwards the running executable can no longer be asked (Linux reports a
    /// replaced one as `… (deleted)`).
    pub fn current() -> Option<Self> {
        let path = std::env::current_exe().ok()?;
        let stamp = stamp(&path);
        Some(Self { path, stamp })
    }

    pub(super) fn replaced(&self) -> bool {
        stamp(&self.path) != self.stamp
    }
}

/// Whether the client starts a stdio server again after it exits.
pub(super) fn respawns(client: Option<&str>) -> bool {
    client.is_some_and(|c| c.starts_with("omp"))
}

/// Add the reconnect notice to a `tools/call` response.
pub(super) fn add_notice(response: &mut Value) {
    if let Some(content) = response["result"]["content"].as_array_mut() {
        // Read by an agent: never translated.
        content.push(json!({
            "type": "text",
            "text": "Atlas was updated while this MCP server was running: it still runs the old \
                     version, so its tools may not match the installed skills and hooks. Ask the \
                     user to run `/mcp reconnect atlas`, or to restart the agent.",
        }));
    }
}
