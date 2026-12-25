//! Running `git` and `gh` for the crew with a deadline: a call that never returns (a stalled clone,
//! a credential prompt, a dead network) is killed with everything it started, instead of holding a
//! task, and with it a checkout lock, forever (#296).

use atlas_core::sys::CommandExt as _;
use std::time::Duration;

/// How long one `git` or `gh` call may run before it is killed.
const CALL_DEADLINE: Duration = Duration::from_secs(120);

/// Test-only: a shortened [`CALL_DEADLINE`].
#[cfg(test)]
pub(crate) static TEST_CALL_DEADLINE: parking_lot::Mutex<Option<Duration>> =
    parking_lot::Mutex::new(None);

pub(crate) fn call_deadline() -> Duration {
    #[cfg(test)]
    if let Some(d) = *TEST_CALL_DEADLINE.lock() {
        return d;
    }
    CALL_DEADLINE
}

/// Run blocking work (a crewmate's git that may sit in its own `core.fsmonitor` for up to
/// [`CALL_DEADLINE`], a walk of its tree) off the async threads: on one they would hold a worker of hostd,
/// and with enough calls stall everyone's. The `Err` is the work's panic.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("blocking work failed: {e}"))
}

/// Test-only: the program started in place of `gh` (a fake that hangs, or records its calls).
#[cfg(test)]
pub(crate) static TEST_GH_PROGRAM: parking_lot::Mutex<Option<String>> =
    parking_lot::Mutex::new(None);

/// A `gh` command (the crew user's `gh` on PATH). Every crew `gh` call starts here.
pub(crate) fn gh_command() -> tokio::process::Command {
    #[cfg(test)]
    if let Some(p) = TEST_GH_PROGRAM.lock().clone() {
        // tree-access: `gh` (or the configured gh path) with hostd's own arguments, no tree cwd
        let mut cmd = tokio::process::Command::new(p);
        cmd.no_window();
        return cmd;
    }
    // tree-access: `gh` (or the configured gh path) with hostd's own arguments, no tree cwd
    let mut cmd = tokio::process::Command::new("gh");
    cmd.no_window();
    cmd
}

/// `gh <args>` to the end, bounded by [`call_deadline`] with its process tree killed (a hung API call
/// or a credential prompt used to hold the task that made it forever). `label` names the call in errors.
pub(crate) async fn gh_output(args: &[&str], label: &str) -> Result<std::process::Output, String> {
    let mut cmd = gh_command();
    cmd.args(args);
    run_bounded(&mut cmd, label, call_deadline()).await
}

/// Run `cmd` to the end and return its output, or an error naming `label` when it could not start
/// or ran past `deadline`. The child leads its own process group (Unix) and the whole tree is killed
/// on the deadline and when this future is dropped (a cancelled task), so nothing it started
/// survives. Stdin is closed: a prompt for a password fails at once instead of waiting.
pub(crate) async fn run_bounded(
    cmd: &mut tokio::process::Command,
    label: &str,
    deadline: Duration,
) -> Result<std::process::Output, String> {
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{label}: not found on PATH"),
        _ => format!("{label}: {e}"),
    })?;
    let mut tree = Tree {
        pid: child.id(),
        done: false,
    };
    // The child is waited for without being consumed: its handle stays open until this function returns, so on
    // Windows its pid is still ours (and its creation time readable) when the tree is ended below, whether it
    // exited or the deadline passed. Ending the tree of a consumed child ended whoever held its pid next.
    let result = tokio::time::timeout(
        deadline,
        crate::crew::engine::wait_with_output(&mut child, None),
    )
    .await;
    // The call is over (or given up on): a helper it left behind must not outlive it.
    tree.kill();
    match result {
        Ok(out) => out.map_err(|e| format!("{label}: {e}")),
        Err(_) => Err(format!("{label}: timed out after {}s", deadline.as_secs())),
    }
}

/// The process tree of a call, killed when it goes out of scope (a dropped future included).
struct Tree {
    pid: Option<u32>,
    done: bool,
}

impl Tree {
    fn kill(&mut self) {
        if self.done {
            return;
        }
        self.done = true;
        let Some(pid) = self.pid else { return };
        // `process_group(0)` made the child's pid its group id, so this is exactly this call's group; on Windows,
        // the process and its descendants.
        atlas_core::sys::kill_tree(pid);
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}
