//! Test-only overrides of what a task would run or ask: the agent binary, the summarizer, the
//! GitHub login state and a pause after the spawn. Process-wide, so a test that sets one holds
//! [`TEST_BIN_LOCK`] for its whole run.

use std::time::Duration;

/// Serialise tests that need to override the spawned agent binary.
/// Hold via `.lock()` for the entire test to prevent races between parallel tests.
#[cfg(unix)]
pub(crate) static TEST_BIN_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
    std::sync::OnceLock::new();

/// Absolute path to a fake agent binary, overrides the agent def's bin.
/// Belongs to the hostd of the test that set it (`test_scope`), not to the process.
pub(super) static TEST_AGENT_BIN: crate::crew::test_scope::PerRuntime<String> =
    crate::crew::test_scope::PerRuntime::new();

/// Set (or clear) the per-test agent binary override.  Always acquire
/// `TEST_BIN_LOCK` first to prevent concurrent tests from racing.
#[cfg(unix)]
pub(crate) fn set_test_agent_bin(bin: Option<&str>) {
    TEST_AGENT_BIN.set(bin.map(str::to_string));
}

/// A pause right after the agent is spawned, so a test can make the agent finish
/// before the runner gets to watch it.
pub(crate) static TEST_PAUSE_AFTER_SPAWN: parking_lot::Mutex<Option<Duration>> =
    parking_lot::Mutex::new(None);

/// A pause right after the agent is spawned and before its session is registered (blocking: the spawner holds the
/// `Hub::spawning` gate then): the window in which an `upgrade` finds the agent running and its session unknown.
/// Belongs to the hostd of the test that set it (`test_scope`).
#[cfg(unix)]
pub(crate) static TEST_PAUSE_BEFORE_REGISTER: crate::crew::test_scope::PerRuntime<Duration> =
    crate::crew::test_scope::PerRuntime::new();

/// Runs right after a turn's session was saved to the crewmate's `session.json`, before the runner looks at how the turn
/// ended: the window in which another task of the crewmate can save its own session over the file. It may block.
#[cfg(test)]
pub(crate) type SessionSavedHook =
    std::sync::Arc<dyn Fn(&crate::crew::store::CrewmateSession) + Send + Sync>;
#[cfg(test)]
pub(crate) static TEST_AFTER_SESSION_SAVED: parking_lot::Mutex<Option<SessionSavedHook>> =
    parking_lot::Mutex::new(None);

/// A pause after the task is stored `running` and before its agent is spawned (after the store check that
/// precedes the spawn), the window in which a cancel finds no session to kill.
/// Belongs to the hostd of the test that set it (`test_scope`).
pub(crate) static TEST_PAUSE_BEFORE_SPAWN: crate::crew::test_scope::PerRuntime<Duration> =
    crate::crew::test_scope::PerRuntime::new();

pub(crate) type BeforeExitCheck = std::sync::Arc<dyn Fn(&dyn Fn() -> bool) + Send + Sync>;
/// Runs in the poll of a terminal agent between the look at its events and the look at its exit, with a probe of
/// whether it has exited. Belongs to the hostd of the test that set it (`test_scope`).
pub(crate) static TEST_BEFORE_EXIT_CHECK: crate::crew::test_scope::PerRuntime<BeforeExitCheck> =
    crate::crew::test_scope::PerRuntime::new();

/// A pause after the task is stored `running` and before its start is pushed (`crew_run` `phase running`): the window
/// in which the store says `running` and the clients have not been told yet.
/// Belongs to the hostd of the test that set it (`test_scope`).
pub(crate) static TEST_PAUSE_BEFORE_START_PUSH: crate::crew::test_scope::PerRuntime<Duration> =
    crate::crew::test_scope::PerRuntime::new();

/// If set, forces the GitHub auth pre-check to return Some(reason).
pub(crate) static TEST_FORCE_GITHUB_AUTH: crate::crew::test_scope::PerRuntime<String> =
    crate::crew::test_scope::PerRuntime::new();

/// Override the result of is_github_logged_in().
pub(crate) static TEST_GITHUB_LOGGED_IN: crate::crew::test_scope::PerRuntime<bool> =
    crate::crew::test_scope::PerRuntime::new();

/// Absolute path to a fake `gh` the login check runs in place of the real one.
pub(super) static TEST_GH_PROGRAM: parking_lot::Mutex<Option<String>> =
    parking_lot::Mutex::new(None);

/// Absolute path to a fake summarizer binary.
pub(super) static TEST_SUMMARIZER_BIN: parking_lot::Mutex<Option<String>> =
    parking_lot::Mutex::new(None);

/// Set (or clear) the per-test summarizer binary override. Its tests run a shell
/// script as the fake summarizer, so they (and this) are unix only.
#[cfg(unix)]
pub(crate) fn set_test_summarizer_bin(bin: Option<&str>) {
    *TEST_SUMMARIZER_BIN.lock() = bin.map(str::to_string);
}
