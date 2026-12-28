//! Whether the omp binary of a run can be told to load only hostd's MCP server (`--only-mcp`, omp 19.4.3).
//!
//! omp discovers the user's and the project's MCP servers next to the one of its extension package, and `atlas setup`
//! writes `atlas mcp` (the project tools no profile decides) into those. `--only-mcp atlas` is what makes the package's
//! server the only one. An omp that does not know the flag fails the turn on it, so hostd asks the binary once
//! (`omp --help`, `omp --version`, as the crewmate's user when it has one) and remembers the answer for that binary:
//! path and modification time, so an update is asked again. A binary that cannot be asked is treated as one that
//! supports it, unremembered: the turn then fails or runs exactly as it did before this check existed.
//!
//! What a binary that does not support it means for a task is decided in `runner::exclusive`.

use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;

use super::launch::{Cmd, Exec, output};
use super::{TurnCancel, program};

/// The first omp that has `--only-mcp` (its changelog, 19.4.3).
pub(crate) const MIN_VERSION: &str = "19.4.3";

/// How long omp may take to print its help.
const PROBE: Duration = Duration::from_secs(20);

/// What was found out about one omp binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Support {
    /// It has `--only-mcp`.
    pub exclusive: bool,
    /// What it says its version is (`omp --version`: `omp/19.4.9`); `unknown` when it did not say.
    pub version: String,
}

type Key = (String, Option<SystemTime>, bool);

static SEEN: Mutex<Option<HashMap<Key, Support>>> = Mutex::new(None);
/// The binaries whose lack of the flag was already said in the audit.
static REPORTED: Mutex<Vec<Key>> = Mutex::new(Vec::new());

/// `true` the first time it is asked for the omp that `exec` would start: the audit line is one per binary.
pub(crate) fn first_report(exec: &Exec) -> bool {
    let k = key(exec);
    let mut seen = REPORTED.lock();
    if seen.contains(&k) {
        return false;
    }
    seen.push(k);
    true
}

fn key(exec: &Exec) -> Key {
    let program = program("omp");
    let path = if program.contains('/') {
        Some(std::path::PathBuf::from(&program))
    } else {
        atlas_core::login_env::which(&program)
    };
    // tree-access: hostd looks at the engine binary's own modification time, never at a path of a crewmate's
    let mtime = path
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok());
    (program, mtime, exec.is_isolated())
}

/// The answer for the omp that `exec` would start, if it was asked before: no process is started.
pub(crate) fn known(exec: &Exec) -> Option<Support> {
    SEEN.lock()
        .as_ref()
        .and_then(|m| m.get(&key(exec)).cloned())
}

/// Test-only: the runtime asks its omp (`--help`) only when its test set this. The fake omps of the other tests are
/// RPC scripts that take a call for the prompt of a turn, and would count the probe as one.
#[cfg(test)]
pub(crate) static TEST_PROBE: crate::crew::test_scope::PerRuntime<()> =
    crate::crew::test_scope::PerRuntime::new();

/// Ask the omp binary `exec` would start, once per binary.
pub(crate) async fn support(exec: &Exec, cancel: &TurnCancel) -> Support {
    // A dry run starts no process, so it asks no omp.
    if exec.replay().is_some() {
        return Support {
            exclusive: true,
            version: "dry run".into(),
        };
    }
    #[cfg(test)]
    if TEST_PROBE.get().is_none() {
        return Support {
            exclusive: true,
            version: "unknown".into(),
        };
    }
    if let Some(found) = known(exec) {
        return found;
    }
    let k = key(exec);
    let ask = |arg: &'static str| async move {
        // Not hostd's own folder: which one that is depends on who started it.
        let mut cmd = Cmd::new(&program("omp"), "/");
        cmd.arg(arg);
        tokio::time::timeout(PROBE, output(exec, cmd, cancel, "omp"))
            .await
            .ok()
            .and_then(Result::ok)
            .filter(|o| o.success())
    };
    let Some(help) = ask("--help").await else {
        // Could not ask: the flag is used as before, and nothing is remembered.
        return Support {
            exclusive: true,
            version: "unknown".into(),
        };
    };
    let version = match ask("--version").await {
        Some(v) => version_of(&v.stdout),
        None => "unknown".into(),
    };
    let found = Support {
        exclusive: help.stdout.contains("--only-mcp"),
        version,
    };
    SEEN.lock()
        .get_or_insert_with(HashMap::new)
        .insert(k, found.clone());
    found
}

/// `omp/19.4.9` (or `omp 19.4.9`, or `19.4.9`) is `19.4.9`.
fn version_of(text: &str) -> String {
    text.split_whitespace()
        .next_back()
        .map(|w| w.rsplit('/').next().unwrap_or(w).trim_start_matches('v'))
        .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .unwrap_or("unknown")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_read_from_the_forms_omp_prints() {
        assert_eq!(version_of("omp/19.4.9\n"), "19.4.9");
        assert_eq!(version_of("omp 19.4.2"), "19.4.2");
        assert_eq!(version_of("v20.0.0"), "20.0.0");
        assert_eq!(version_of("nothing useful"), "unknown");
        assert_eq!(version_of(""), "unknown");
    }
}
