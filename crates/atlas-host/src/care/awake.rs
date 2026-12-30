//! The Mac stays awake while an agent works. One that is left alone turns its screen off, locks, and then sleeps for being
//! idle, which stops every agent, terminal and debug session. Only that sleep is held off: the screen still turns off and
//! locks, and closing the lid or choosing Sleep still sleeps.

use std::process::Stdio;
use std::sync::Weak;
use std::time::Duration;

use tokio::process::{Child, Command};

use crate::agents::State;
use crate::server::Hub;

/// An agent that said nothing for this long is not taken for one at work: its end may never have been heard, and the
/// computer would not sleep again.
const SILENT_MS: u64 = 3_600_000;

/// An agent, a chat or a crewmate is in a turn. A part that cannot be asked is stuck: it does not count.
fn at_work(hub: &Hub) -> bool {
    let now = super::now_ms();
    let agent =
        hub.agents.all().values().any(|a| {
            matches!(a.state, State::Working) && now.saturating_sub(a.updated_at) < SILENT_MS
        });
    agent
        || hub.chat.try_running(super::LOCK_WAIT) == Some(true)
        || hub.crew.runners.try_any_running(super::LOCK_WAIT) == Some(true)
}

/// macOS's own tool. `-w`: it ends with this hostd, however that ends.
fn hold() -> Option<Child> {
    Command::new("/usr/bin/caffeinate")
        .args(["-i", "-w", &std::process::id().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()
}

/// Looks every `every`. Let go only after two looks with nothing at work: a next turn often follows at once.
pub(crate) async fn watch(hub: Weak<Hub>, every: Duration) {
    let mut held: Option<Child> = None;
    let mut before = false;
    loop {
        tokio::time::sleep(every).await;
        let Some(hub) = hub.upgrade() else { return };
        let now = at_work(&hub);
        if !(now || before) {
            held = None;
        } else if held
            .as_mut()
            .is_none_or(|c| !matches!(c.try_wait(), Ok(None)))
        {
            held = hold();
        }
        before = now;
    }
}
