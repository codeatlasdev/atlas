//! Starting a terminal and registering it, and what follows its program.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::Hub;
use crate::pty::Session;

/// How long a live upgrade waits for the spawns in flight.
#[cfg(unix)]
pub(super) const SPAWN_WAIT: std::time::Duration = std::time::Duration::from_secs(15);
// i18n-ignore: the text of a failed reply of a daemon that is being replaced; its `pty_create` reply is coded
// `hostd.updating`, which clients translate
pub(super) const UPDATING: &str = "hostd is updating: ask again";

/// Start a terminal and register it, as one thing: a live upgrade waits for it instead of leaving it to two readers,
/// and a daemon that is stopping ends it instead of leaving it behind. Off the runtime: the first spawn of a daemon
/// whose probe has not finished waits for the login shell's rc files, and forking a pty blocks too.
pub(crate) async fn start_session(
    hub: &Arc<Hub>,
    req: crate::protocol::PtyCreate,
) -> Result<Arc<Session>, String> {
    let hub = hub.clone();
    tokio::task::spawn_blocking(move || {
        let _in_flight = hub.spawning.read();
        // A folder on a dead network mount.
        #[cfg(unix)]
        if let Some(ms) = crate::keeper::fault("HOSTD_SPAWN_MS") {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        if hub.handing.load(Ordering::SeqCst) {
            return Err(UPDATING.to_string());
        }
        let s = Session::spawn(req, &hub.scroll_dir).map_err(|e| format!("{e:#}"))?;
        idle_agent_on_exit(&hub, &s);
        if !hub.register_session(s.id.clone(), s.clone()) {
            let _ = s.signal("KILL");
            // i18n-ignore: the text of a failed reply of a daemon that is stopping
            return Err("hostd is stopping".to_string());
        }
        Ok(s)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// When the program in an agent's pane exits, the agent goes idle: hostd sees the exit
/// itself, so this holds with the app closed (phones would otherwise show a dead agent
/// as working). Listens like a client that wants no output; a program that already ended
/// is announced to the listener at once (`Session::attach`), so it goes idle too.
pub(super) fn idle_agent_on_exit(hub: &Hub, s: &Arc<Session>) {
    let Some(pane) = s.meta.scope.pane_key.clone() else {
        return;
    };
    let (tx, mut rx) = crate::pty::out_channel();
    s.attach(
        hub.next_conn.fetch_add(1, Ordering::Relaxed),
        tx,
        false,
        false,
    );
    let agents = hub.agents.clone();
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if line.contains(r#""ev":"pty_exit""#) {
                agents.idle(&pane);
                break;
            }
        }
    });
}
