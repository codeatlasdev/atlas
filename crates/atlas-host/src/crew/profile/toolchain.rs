//! The `toolchain` of a profile: programs the work needs, checked before the agent's first turn.
//!
//! An entry is a command line (`air -v`, `go version`) but hostd only looks for its program, the first word, where
//! the crewmate's agent looks for programs. It never runs the line: the profile is text a pull request can change,
//! and running it as hostd would be a way around every policy rule. The agent reads versions itself, under policy.
//!
//! Where the agent looks depends on how it runs. A crewmate that is its own Linux user gets the spawn helper's
//! pinned directories ([`crate::crew::spawn::exec::ENGINE_DIRS`]): a tool in the crew user's `~/go/bin` is not
//! there for it, and is reported missing. Any other crewmate runs with hostd's own `PATH`.
//!
//! Rust is the one toolchain hostd looks into, because a rustup proxy answers for any version: `cargo` on the `PATH`
//! does not mean the pinned channel, its `rustfmt` and `clippy` or its targets are there, and for a crewmate that is
//! its own user rustup would download them into its home. When a `toolchain` entry names a Rust tool and the project has
//! a `rust-toolchain.toml`, [`Profile::rust_gap`] checks the pin against the server's shared `RUSTUP_HOME`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use crate::crew::profile::Profile;
use crate::crew::toolchain::{self as rust, RustPin};

/// The program of a toolchain entry: its first word, when that is a program name (letters, digits and `. _ + -`;
/// never a path, so an entry cannot point outside the directories searched).
pub(crate) fn program_of(entry: &str) -> Option<&str> {
    let program = entry.split_whitespace().next()?;
    program
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        .then_some(program)
}

/// A repository's `rust-toolchain.toml` and what of it the shared home of the server lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RustGap {
    /// The pin file it came from (`rust-toolchain.toml`).
    pub file: &'static str,
    pub pin: RustPin,
    /// Empty when the shared home meets the pin.
    pub missing: rust::Missing,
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
    /// The `gate`, when it starts with `atlas run` or `atlas work run` (`atlas run --heavy -- bun run check`): the `gate`
    /// tool already runs the gate through the heavy queue, so the wrapper is refused and not run twice.
    pub(crate) fn queued_gate(&self) -> Option<&str> {
        let gate = self.gate.as_deref()?;
        let mut words = gate.split_whitespace();
        let atlas = words.next() == Some("atlas");
        let run = match words.next() {
            Some("work") => words.next() == Some("run"),
            word => word == Some("run"),
        };
        (atlas && run).then_some(gate)
    }

    /// The `toolchain` entries whose program is in none of the directories of `path`, in the profile's order. With
    /// `rust` set (the project pins its toolchain), the Rust tools are left out: the pin answers for them, met or not,
    /// and the fix for an unmet pin installs their proxies too.
    pub(crate) fn missing_tools(&self, path: &OsStr, rust: Option<&RustGap>) -> Vec<Missing> {
        self.toolchain
            .iter()
            .filter_map(|command| {
                let tool = program_of(command)?;
                if rust.is_some() && is_rust_tool(tool) {
                    return None;
                }
                (!installed(tool, path)).then(|| Missing {
                    tool: tool.to_string(),
                    command: command.clone(),
                })
            })
            .collect()
    }
}

/// The part of a [`Profile::queued_gate`] that puts it in the queue, as the project wrote it: up to `--`, or all of it.
pub(crate) fn queue_wrapper(gate: &str) -> &str {
    gate.find(" -- ").map_or(gate, |at| &gate[..at + 3])
}

/// Whether `program` is one of rustup's proxies (or a cargo subcommand): what a profile's `toolchain` names when the
/// project needs Rust, and what the pin of `rust-toolchain.toml` decides.
fn is_rust_tool(program: &str) -> bool {
    matches!(
        program,
        "cargo" | "rustc" | "rustup" | "rustfmt" | "rustdoc" | "clippy-driver" | "rust-analyzer"
    ) || program.starts_with("cargo-")
}

impl Profile {
    /// The project's pinned Rust toolchain against the shared `rustup_home` of the server, when the profile asks for a
    /// Rust tool in its `toolchain` (`cargo --version`; a profile that names none needs no Rust) and the work tree at
    /// `work` has a `rust-toolchain.toml`. A pin that cannot be read or names nothing installable is `None`: the
    /// first-word probe applies, and rustup reports the pin itself, at once, because auto-install is off for crewmates.
    pub(crate) fn rust_gap(&self, work: &Path, rustup_home: &Path) -> Option<RustGap> {
        if !self
            .toolchain
            .iter()
            .any(|e| program_of(e).is_some_and(is_rust_tool))
        {
            return None;
        }
        let (pin, file) = RustPin::read(work).ok().flatten()?;
        let missing = pin.missing(&rust::read_installed(rustup_home));
        Some(RustGap { file, pin, missing })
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
