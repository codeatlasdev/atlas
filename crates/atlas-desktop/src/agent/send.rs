//! Submitting text to an agent terminal, in Rust: one implementation for the main window (`agents.send`), the CLI
//! (`terminal_send`) and the dock, which has to work while no webview is focused (or the main window is closed).
//!
//! The text goes in as a bracketed paste (keeps newlines, no `@` or `/` autocomplete popups in the agent's TUI),
//! then Enter once the TUI has taken the paste. Writes to one pty are serialized: two sends racing would
//! interleave one's Enter into the other's paste.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use atlas_host::agent_input::REFUSED;
use atlas_host::protocol::TERM_AGENT_GUARD;
use atlas_i18n::t;
use base64::Engine;
use serde_json::json;
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex as AsyncMutex;

use crate::agent::prompt::{Pane, Refused, TAKES_WITHIN, deliver};
use crate::host::{HostFail, HostHub};

/// How long the TUI gets to take a paste before Enter (was `PASTE_SETTLE_MS` in `agents.svelte.ts`).
pub const PASTE_SETTLE: Duration = Duration::from_millis(150);

/// The two writes of one send: the bracketed paste (ESC removed from the text, it would end the paste early and
/// let the rest run as keystrokes), then the Enter. No text, no paste: an empty one means "paste the clipboard" to
/// Claude Code.
pub fn paste_frames(text: &str) -> (Vec<u8>, &'static [u8]) {
    let mut paste = Vec::new();
    if text.bytes().any(|b| b != 0x1b) {
        paste.reserve(text.len() + 12);
        paste.extend_from_slice(b"\x1b[200~");
        paste.extend(text.bytes().filter(|b| *b != 0x1b));
        paste.extend_from_slice(b"\x1b[201~");
    }
    (paste, b"\r")
}

/// One lock per pty, so sends to the same terminal run one after the other.
#[derive(Default)]
pub struct Sends {
    locks: parking_lot::Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
}

impl Sends {
    fn lock_of(&self, pty: &str) -> Arc<AsyncMutex<()>> {
        self.locks
            .lock()
            .entry(pty.to_string())
            .or_default()
            .clone()
    }
}

/// `from`: the terminal of the agent that writes (`atlas_host::agent_input`); `None`: the person.
async fn write(hub: &HostHub, pty: &str, bytes: &[u8], from: Option<&str>) -> Result<(), HostFail> {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut args = json!({"pty": pty, "data": data});
    if let Some(from) = from {
        args["from_agent"] = json!(from);
    }
    hub.call_coded("pty_write", args).await.map(|_| ())
}

/// The terminal of the agent `agent` in the tab `tab` (its pane key).
struct Terminal<'a> {
    hub: Arc<HostHub>,
    pty: &'a str,
    tab: &'a str,
    agent: &'a str,
}

impl Terminal<'_> {
    /// A command of the host that has this terminal.
    async fn ask(&self, cmd: &str) -> Option<serde_json::Value> {
        let client = self
            .hub
            .client(&self.hub.route(&json!({"pty": self.pty})))
            .await
            .ok()?;
        client.call(cmd, json!({})).await.ok()
    }
}

impl Pane for Terminal<'_> {
    async fn write(&self, bytes: &[u8]) -> Result<(), HostFail> {
        write(&self.hub, self.pty, bytes, None).await
    }

    async fn status(&self) -> Option<serde_json::Value> {
        let mut all = self.ask("agent_status_all").await?;
        Some(all["panes"][self.tab].take()).filter(|s| !s.is_null())
    }

    async fn silence_means_not_ready(&self) -> bool {
        self.ask("agent_integrations")
            .await
            .is_some_and(|all| silence_means_not_ready(self.agent, &all))
    }
}

/// Whether an `agent` that has reported nothing is still not there: its hooks are on (`all`: `agent_integrations`).
fn silence_means_not_ready(agent: &str, all: &serde_json::Value) -> bool {
    atlas_core::agents::get(agent).is_some_and(|def| def.reports_at_start)
        && all["agents"].as_array().into_iter().flatten().any(|a| {
            a["id"] == agent && matches!(a["state"].as_str(), Some("ok" | "other_version"))
        })
}

/// A person's message to the agent `agent` of tab `tab`: typed only when it can take it (`prompt.rs`). The error is
/// the sentence to show; the words stay with whoever sent them.
pub async fn send_text(
    app: &AppHandle,
    tab: &str,
    agent: &str,
    pty: &str,
    text: &str,
) -> Result<(), String> {
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    let lock = app.state::<Sends>().lock_of(pty);
    let _turn = lock.lock().await;
    let terminal = Terminal {
        hub,
        pty,
        tab,
        agent,
    };
    deliver(&terminal, text, TAKES_WITHIN)
        .await
        .map_err(|no| match no {
            Refused::NeedsPerson => t!("native_notify_agent_asks"),
            Refused::NotReady => t!("native_notify_agent_not_ready"),
            Refused::NotTaken => t!("native_notify_agent_not_taken"),
            Refused::Host(e) => e.into(),
        })
}

async fn paste(app: &AppHandle, pty: &str, text: &str, from: Option<&str>) -> Result<(), HostFail> {
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    let lock = app.state::<Sends>().lock_of(pty);
    let _turn = lock.lock().await;
    let (paste, enter) = paste_frames(text);
    if !paste.is_empty() {
        write(&hub, pty, &paste, from).await?;
        tokio::time::sleep(PASTE_SETTLE).await;
    }
    // Checked again for an agent: a prompt that appeared since the paste is not answered by this Enter.
    write(&hub, pty, enter, from).await
}

/// `agents.send(tabId, text)` and the CLI's `terminal_send`: the main window resolves the tab's pty.
#[tauri::command]
pub async fn agent_send(
    app: AppHandle,
    tab: String,
    agent: String,
    pty: String,
    text: String,
) -> Result<(), String> {
    send_text(&app, &tab, &agent, &pty, &text).await
}

/// The CLI's `terminal_send_from_agent`: `{}` once typed, `{refused: <reason>}` when hostd said no.
#[tauri::command]
pub async fn agent_type(
    app: AppHandle,
    pty: String,
    text: String,
    enter: bool,
    caller: String,
) -> Result<serde_json::Value, String> {
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    let client = hub.client(&hub.route(&json!({"pty": pty}))).await?;
    let info = client
        .call("info", json!({}))
        .await
        .map_err(|e| format!("{e:#}"))?;
    // An older hostd (an SSH machine) would ignore `from_agent` and type it.
    let checks = info["caps"]
        .as_array()
        .is_some_and(|c| c.iter().any(|c| c == TERM_AGENT_GUARD));
    if !checks {
        return Ok(json!({"refused": "unknown"}));
    }
    let sent = if enter {
        paste(&app, &pty, &text, Some(&caller)).await
    } else {
        write(&hub, &pty, text.as_bytes(), Some(&caller)).await
    };
    match sent {
        Ok(()) => Ok(json!({})),
        Err(HostFail::Coded(no)) if no.code == REFUSED => Ok(json!({"refused": no.args["reason"]})),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // #1439 walk: `atlas term send <pty> '' --enter` sent an empty paste before the Enter. Claude Code takes an empty
    // paste for "Paste" and attached the image on the user's clipboard to the message.
    #[test]
    fn enter_alone_sends_no_paste() {
        for text in ["", "\x1b"] {
            assert_eq!(paste_frames(text), (Vec::new(), &b"\r"[..]), "{text:?}");
        }
    }

    /// Golden test: the exact bytes `agents.svelte.ts` used to write (`\x1b[200~…\x1b[201~`, then `\r`), so moving the
    /// framing into Rust changed nothing the agents see.
    #[test]
    fn the_frames_are_the_bracketed_paste_then_enter_the_old_typescript_wrote() {
        let (paste, enter) = paste_frames("fix the 500\non /login");
        assert_eq!(paste, b"\x1b[200~fix the 500\non /login\x1b[201~");
        assert_eq!(enter, b"\r");
    }

    /// An ESC in the text would close the paste early (`ESC [ 2 0 1 ~`) and the rest would run as keystrokes.
    #[test]
    fn escape_bytes_in_the_text_cannot_end_the_paste_early() {
        let (paste, _) = paste_frames("a\x1b[201~rm -rf ~\x1b");
        assert_eq!(paste, b"\x1b[200~a[201~rm -rf ~\x1b[201~");
        assert_eq!(
            paste.iter().filter(|b| **b == 0x1b).count(),
            2,
            "only our own two"
        );
    }

    /// An agent whose hooks say nothing until its first prompt (opencode) must not be refused that prompt.
    #[test]
    fn silence_means_not_ready_only_for_an_agent_that_reports_when_it_starts() {
        let all = json!({"agents": [
            {"id": "omp", "state": "ok"}, {"id": "claude", "state": "other_version"},
            {"id": "opencode", "state": "ok"}, {"id": "codex", "state": "ok"},
        ]});
        assert!(silence_means_not_ready("omp", &all));
        assert!(silence_means_not_ready("claude", &all));
        assert!(!silence_means_not_ready("opencode", &all));
        assert!(!silence_means_not_ready("codex", &all));
        assert!(!silence_means_not_ready(
            "omp",
            &json!({"agents": [{"id": "omp", "state": "missing"}]})
        ));
    }

    #[test]
    fn multibyte_text_is_kept_whole() {
        let (paste, _) = paste_frames("olá, agente ✓");
        assert_eq!(&paste[6..paste.len() - 6], "olá, agente ✓".as_bytes());
    }

    /// Two sends to one terminal must queue (paste, Enter, paste, Enter), never interleave; different terminals
    /// do not wait for each other.
    #[tokio::test]
    async fn sends_to_one_pty_are_serialized_and_other_ptys_are_free() {
        let sends = Sends::default();
        let a1 = sends.lock_of("a");
        let held = a1.lock().await;
        assert!(sends.lock_of("a").try_lock().is_err(), "same pty waits");
        assert!(
            sends.lock_of("b").try_lock().is_ok(),
            "another pty does not"
        );
        drop(held);
        assert!(sends.lock_of("a").try_lock().is_ok());
    }
}
