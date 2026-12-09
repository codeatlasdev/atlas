//! The `toolchain` of a profile: programs the work needs, checked before the agent's first turn.
//!
//! An entry is a command line (`air -v`, `go version`) but hostd only looks for its program, the first word, where
//! the crewmate's agent looks for programs. It never runs the line: the profile is text a pull request can change,
//! and running it as hostd would be a way around every policy rule. The agent reads versions itself, under policy.
//!
//! Where the agent looks depends on how it runs. A crewmate that is its own Linux user gets the spawn helper's
//! pinned directories ([`crate::crew::spawn::exec::ENGINE_DIRS`]): a tool in the crew user's `~/go/bin` is not
//! there for it, and is reported missing. Any other crewmate runs with hostd's own `PATH`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use crate::crew::profile::Profile;

/// The program of a toolchain entry: its first word, when that is a program name (letters, digits and `. _ + -`;
/// never a path, so an entry cannot point outside the directories searched).
pub(crate) fn program_of(entry: &str) -> Option<&str> {
    let program = entry.split_whitespace().next()?;
    program
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        .then_some(program)
}

/// The directories the agent of a crewmate looks for programs in, `isolated` or not.
pub(crate) fn agent_path(isolated: bool) -> OsString {
    #[cfg(unix)]
    if isolated {
        return crate::crew::spawn::exec::ENGINE_DIRS.join(":").into();
    }
    let _ = isolated;
    std::env::var_os("PATH").unwrap_or_default()
}

/// A tool a profile needs that is not installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Missing {
    /// The program.
    pub tool: String,
    /// The entry of the profile it came from.
    pub command: String,
}

impl Profile {
    /// The `gate`, when it starts with `atlas run` (`atlas run --heavy -- bun run check`): the `gate` tool already runs
    /// the gate through the heavy queue, so the wrapper is refused and not run twice.
    pub(crate) fn queued_gate(&self) -> Option<&str> {
        let gate = self.gate.as_deref()?;
        let mut words = gate.split_whitespace();
        (words.next() == Some("atlas") && words.next() == Some("run")).then_some(gate)
    }

    /// The `toolchain` entries whose program is in none of the directories of `path`, in the profile's order.
    pub(crate) fn missing_tools(&self, path: &OsStr) -> Vec<Missing> {
        self.toolchain
            .iter()
            .filter_map(|command| {
                let tool = program_of(command)?;
                (!installed(tool, path)).then(|| Missing {
                    tool: tool.to_string(),
                    command: command.clone(),
                })
            })
            .collect()
    }
}

/// Whether `program` is an executable file of a directory of `path`.
fn installed(program: &str, path: &OsStr) -> bool {
    std::env::split_paths(path).any(|dir| {
        // An empty entry of PATH is the current directory, which is the work tree: never search it.
        !dir.as_os_str().is_empty() && dir.is_absolute() && runnable(&dir, program)
    })
}

#[cfg(unix)]
fn runnable(dir: &Path, program: &str) -> bool {
    // tree-access: the mode bits of a stat, below; nothing is opened
    use std::os::unix::fs::PermissionsExt;
    // tree-access: a stat of a program in a system directory of PATH; nothing is opened
    std::fs::metadata(dir.join(program))
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runnable(dir: &Path, program: &str) -> bool {
    ["", ".exe", ".cmd", ".bat"].iter().any(|ext| {
        // tree-access: a stat of a program in a directory of PATH; nothing is opened
        std::fs::metadata(dir.join(format!("{program}{ext}"))).is_ok_and(|m| m.is_file())
    })
}
