//! Why the last run ended. The runner (and an owner TUI) writes the cause into `.logs/.tui-status.json` on the way
//! out, so `atlas_status` can answer "did a person quit, was it a signal, did it crash?" after the process is gone.
//! Machine text, never translated: `quit by user`, `signal SIGTERM from pid 4182`, `panic: <message> at <file:line>`.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// The status file's key (a string; absent while the run lives, since every heartbeat rewrites the file).
pub const KEY: &str = "last_exit";

/// The cause of a quit the user asked for in the TUI.
pub const QUIT_BY_USER: &str = "quit by user";
/// The cause of a `shutdown` request on the control socket (`atlas down`, or a client's "stop the runner").
pub const SHUTDOWN_REQUEST: &str = "stopped by a shutdown request (atlas down)";

fn status_path(log_dir: &Path) -> PathBuf {
    log_dir.join(".tui-status.json")
}

/// Put `cause` into the status file under [`KEY`], keeping the rest of the last snapshot (the final states of the
/// services). Best effort: a run that is already going away has nowhere to report a failed write.
pub fn record(log_dir: &Path, cause: &str) {
    let path = status_path(log_dir);
    let mut obj = atlas_core::fs::read_to_string_replaced(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        })
        .unwrap_or_else(|| {
            // No snapshot yet (a crash before the first heartbeat): still say who left, so a reader
            // learns "process N is not alive" came with a reason.
            let mut o = Map::new();
            o.insert("pid".into(), std::process::id().into());
            o
        });
    obj.insert(KEY.into(), cause.into());
    if let Ok(text) = serde_json::to_string(&Value::Object(obj)) {
        let _ = atlas_core::fs::write_atomic(&path, text.as_bytes(), atlas_core::fs::Mode::Default);
    }
}

/// The recorded cause of the last run that ended in `root_dir`, if it said why.
pub fn read(root_dir: &Path) -> Option<String> {
    let text =
        atlas_core::fs::read_to_string_replaced(&status_path(&super::log_dir(root_dir))).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v[KEY].as_str().map(str::to_string)
}

/// `panic: <message> at <file:line>` for a panic payload.
fn panic_cause(info: &std::panic::PanicHookInfo<'_>) -> String {
    let msg = info
        .payload()
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic payload");
    match info.location() {
        Some(l) => format!("panic: {msg} at {}:{}", l.file(), l.line()),
        None => format!("panic: {msg}"),
    }
}

/// Chain a panic hook that records the panic as the cause (after whatever hook was installed before, so the
/// crash report and the terminal restore still run first). A panic of a task that the runtime survives writes it
/// too, and the next heartbeat (a second later) rewrites the file without it.
pub fn install_panic_hook(log_dir: PathBuf) {
    let inner = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        inner(info);
        record(&log_dir, &panic_cause(info));
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_keeps_the_snapshot_and_read_returns_the_cause() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join(".logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(
            logs.join(".tui-status.json"),
            r#"{"pid":7,"services":{"api":{"state":"stopped"}}}"#,
        )
        .unwrap();
        assert_eq!(read(dir.path()), None, "a live snapshot says nothing");
        record(&logs, "signal SIGTERM from pid 42");
        assert_eq!(
            read(dir.path()).as_deref(),
            Some("signal SIGTERM from pid 42")
        );
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(logs.join(".tui-status.json")).unwrap())
                .unwrap();
        assert_eq!(v["pid"], 7);
        assert_eq!(
            v["services"]["api"]["state"], "stopped",
            "the snapshot stays"
        );
    }

    #[test]
    fn record_without_a_snapshot_still_leaves_the_cause_and_a_pid() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join(".logs");
        record(&logs, "quit by user");
        assert_eq!(read(dir.path()).as_deref(), Some("quit by user"));
    }

    /// A real panic on the main path of a process: the hook runs, records, and the previous hook still runs.
    #[test]
    fn the_panic_hook_records_the_message_and_location_and_chains() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join(".logs");
        let chained = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = chained.clone();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |_| {
            seen.store(true, std::sync::atomic::Ordering::SeqCst);
        }));
        install_panic_hook(logs.clone());
        let _ = std::panic::catch_unwind(|| panic!("boom {}", 7));
        std::panic::set_hook(previous);
        assert!(chained.load(std::sync::atomic::Ordering::SeqCst));
        let cause = read(dir.path()).expect("recorded");
        assert!(
            cause.starts_with("panic: boom 7 at ") && cause.contains("last_exit.rs:"),
            "{cause}"
        );
    }
}
