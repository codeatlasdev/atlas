//! GPU terminal: one native view per tab laid over the pane, drawn by `atlas-term`.
//!
//! Per terminal, as in Ghostty: a reader task (hostd `pty_attach_raw` → `Vt`), a render
//! thread (snapshot → wgpu, woken only by new bytes or a resize), and writes (keys,
//! paste, VT replies) through the hostd connection. Clicks pass through the view to the
//! webview (`hitTest:` → nil), so focus and keyboard stay in the frontend for now.
//! Local hostd only: the raw stream is a dedicated socket connection. macOS only (AppKit view).
//!
//! This file is the registry of open terminals plus the pty/clipboard/main-thread helpers.
//! The `#[tauri::command]`s live by concern: `lifecycle` (open/bounds/close), `keys`
//! (input, scrolling, prompts), `mouse` (pointer reports to programs), `wheel` (wheel and trackpad), `select` (selection,
//! links, search), `settings` (theme, prefs, font, focus, stats); `render_loop`, `mac` and
//! `shared` are the machinery.

mod blink;
mod keys;
mod lifecycle;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as native;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as native;
mod mouse;
pub mod probe;
mod pumped;
mod release;
mod render_loop;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod ride;
#[cfg(target_os = "macos")]
mod ride_mac;
mod select;
mod settings;
mod shared;
mod stream;
#[cfg(any(target_os = "macos", test))]
mod system;
mod watchdog;
mod wheel;

pub use native::{read_clipboard, read_primary, write_clipboard, write_primary};

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, OnceLock};
use std::thread::JoinHandle;

use base64::Engine;
use parking_lot::Mutex;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::host::HostHub;
use shared::Shared;

pub use keys::*;
pub use lifecycle::*;
pub use mouse::*;
pub use native::install_system_observers;
#[cfg(target_os = "linux")]
pub use native::{set_window_clear, window_wanted};
#[cfg(target_os = "macos")]
pub(crate) use ride_mac::frame as ride_frame;
pub use select::*;
pub use settings::*;
pub use wheel::*;

/// `terminal.*` settings for a GPU terminal (defaults when absent).
#[derive(serde::Deserialize)]
#[serde(default)]
pub struct TermPrefs {
    pub(super) font_size: f32,
    pub(super) scrollback: usize,
    /// Memory cap of the scrollback in bytes of cells (`terminal.scrollback_bytes`); the tighter of the two wins.
    pub(super) scrollback_bytes: usize,
    /// `block` | `bar` | `underline` | `hollow`.
    pub(super) cursor_shape: String,
    pub(super) cursor_blink: bool,
    /// OSC 52 (program writes the clipboard): `allow` | `ask` | `deny`.
    pub(super) osc52: String,
    /// Programming ligatures (calt/liga).
    pub(super) ligatures: bool,
    /// Font family candidates, first installed one wins; empty / none installed =
    /// the bundled JetBrains Mono.
    pub(super) font_family: Vec<String>,
    /// Embolden glyphs slightly (Ghostty `font-thicken`).
    pub(super) font_thicken: bool,
}

impl TermPrefs {
    pub(super) fn font_spec(&self) -> atlas_term::FontSpec {
        atlas_term::FontSpec {
            families: self
                .font_family
                .iter()
                .map(|f| f.trim().to_string())
                .filter(|f| !f.is_empty())
                .collect(),
            thicken: self.font_thicken,
        }
    }
}

impl Default for TermPrefs {
    fn default() -> Self {
        Self {
            font_size: 12.5,
            scrollback: 10_000,
            scrollback_bytes: 64 << 20,
            cursor_shape: "block".into(),
            cursor_blink: false,
            // Ghostty's default: a program may not overwrite the clipboard unasked.
            osc52: "ask".into(),
            ligatures: true,
            font_family: Vec::new(),
            font_thicken: false,
        }
    }
}

struct Term {
    pty: String,
    shared: Arc<Shared>,
    render: Option<JoinHandle<()>>,
    reader: tauri::async_runtime::JoinHandle<()>,
    /// Drains `Shared::writer` into hostd.
    writer: tauri::async_runtime::JoinHandle<()>,
}

/// The registry of open terminals. **Never taken on a render thread** (`render_loop`): commands,
/// the reader and the system observers take it briefly to find a terminal's `Shared` and let go
/// before doing anything slow, so a stuck renderer cannot hold it and freeze the other tabs.
static TERMS: LazyLock<Mutex<HashMap<String, Term>>> = LazyLock::new(Default::default);
/// Set at first `term_open`; lets non-command paths (VT callbacks) reach the app.
static APP: OnceLock<AppHandle> = OnceLock::new();

fn with_term(tab: &str) -> Result<Arc<Shared>, String> {
    let t = TERMS.lock();
    let t = t
        .get(tab)
        .ok_or_else(|| format!("no terminal for tab {tab}"))?;
    Ok(t.shared.clone())
}

/// Every open terminal's shared state; the registry lock is not held after this returns.
#[cfg(target_os = "macos")]
fn all_shared() -> Vec<Arc<Shared>> {
    TERMS.lock().values().map(|t| t.shared.clone()).collect()
}

/// The terminal of `tab`, or every open one when omitted.
fn targets(tab: Option<&str>) -> Result<Vec<Arc<Shared>>, String> {
    let terms = TERMS.lock();
    match tab {
        Some(t) => terms
            .get(t)
            .map(|t| vec![t.shared.clone()])
            .ok_or_else(|| format!("no terminal for tab {t}")),
        None => Ok(terms.values().map(|t| t.shared.clone()).collect()),
    }
}

/// Every open terminal with its tab id, as owned handles. The registry lock is held only for
/// the clone: anything slow (the VT lock a feeding reader holds, a render thread's state) must
/// be taken from these handles, never under `TERMS`, or one busy terminal stalls every
/// `term_*` command (`with_term` and `targets` queue on the same mutex).
fn open_terms() -> Vec<(String, Arc<Shared>)> {
    TERMS
        .lock()
        .iter()
        .map(|(tab, t)| (tab.clone(), t.shared.clone()))
        .collect()
}

/// What this session can do and whether the native terminal is in use (`apps/desktop/src/lib/stores/gpu.svelte.ts`).
/// macOS always has it. Linux decides from the session, the compositor, the GPU and the setting (`linux/capability.rs`).
#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn term_capability() -> serde_json::Value {
    json!({"available": true, "reason": null, "adapter": null, "setting": true, "active": true})
}

#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn term_capability(app: AppHandle) -> native::Capability {
    native::capability(&app).await
}

/// Send queued pty input one request after the other, so it reaches the program in the
/// order it was typed (one task per write could swap a paste and its ⏎). After a request that was refused, what
/// waited behind it is dropped: a paste is cut where the person is told it was, never in the middle.
async fn drain<F: Future<Output = bool>>(
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    mut send: impl FnMut(Vec<u8>) -> F,
) {
    while let Some(b) = rx.recv().await {
        if !send(b).await {
            while rx.try_recv().is_ok() {}
        }
    }
}

/// The pty input queue of a terminal: a sender for `Shared::writer` and its drain task.
fn pty_writer(
    app: &AppHandle,
    pty: &str,
) -> (
    tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    tauri::async_runtime::JoinHandle<()>,
) {
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    let pty = pty.to_string();
    let app = app.clone();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tauri::async_runtime::spawn(drain(rx, move |b: Vec<u8>| {
        let (hub, pty, app) = (hub.clone(), pty.clone(), app.clone());
        async move {
            let data = base64::engine::general_purpose::STANDARD.encode(&b);
            let sent = hub
                .write_pty(json!({"pty": pty, "data": data}), |ev| {
                    drop(app.emit("host://event", ev));
                })
                .await;
            let Err(error) = sent else { return true };
            let _ = app.emit("term://input-failed", json!({"pty": pty, "error": error}));
            false
        }
    }));
    (tx, task)
}

/// hostd says `pty`'s program printed (`pty_activity`, at most once a second): a view whose own stream brought
/// nothing for a while attaches again.
pub fn activity(pty: &str) {
    for (_, t) in TERMS.lock().iter().filter(|(_, t)| t.pty == pty) {
        t.shared.activity();
    }
}

/// hostd gave `pty` a new program after a reboot or a crash (`pty_returned`): its views show that one. The page keeps
/// the view of a tab that stays, so nothing else would ask.
pub fn returned(pty: &str) {
    for (_, t) in TERMS.lock().iter().filter(|(_, t)| t.pty == pty) {
        t.shared.pumped.returned.notify_one();
    }
}

/// hostd came back (restart, live upgrade): reattach every GPU terminal's raw stream and
/// replay its output from scratch. A pty that died with the old daemon keeps its last screen.
pub async fn reattach_all() {
    let terms: Vec<(String, String, Arc<Shared>)> = TERMS
        .lock()
        .iter()
        .map(|(tab, t)| (tab.clone(), t.pty.clone(), t.shared.clone()))
        .collect();
    for (tab, pty, sh) in terms {
        match atlas_host::client::attach_raw(&atlas_host::paths::base(), &pty, true).await {
            Ok(raw) => {
                // A host that says how long the replay is gets the screen swapped once it is all there (`Replay`).
                if raw.info["replay"].is_null() {
                    sh.vt.reset();
                    sh.redraw();
                }
                let dir = atlas_host::paths::base();
                let reader = stream::spawn_reader(sh, dir, pty.clone(), raw);
                match TERMS.lock().get_mut(&tab) {
                    Some(t) => std::mem::replace(&mut t.reader, reader).abort(),
                    None => reader.abort(),
                }
            }
            // i18n-ignore: log
            Err(e) => eprintln!("reattach terminal {tab} (pty {pty}): {e:#}"),
        }
    }
}

fn on_main<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(guarded(f));
    })
    .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}

/// Run `f`, turning a panic into the `Err` it would have been. Incident (#166): a wgpu panic inside
/// the surface creation unwound the main-thread closure, dropping the reply sender, and the render
/// thread only saw "receiving on a closed channel" and lost the cause (and, for an open, the tab).
/// The message now says what failed, and the caller's `Err` path (a rebuild keeps its old
/// renderer and is retried) takes over.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let why = p
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| p.downcast_ref::<&str>().copied())
            .unwrap_or("unknown panic");
        Err(format!("panicked on the main thread: {why}"))
    })
}
#[cfg(test)]
mod tests {
    // #166: a panic in a main-thread closure surfaced as "receiving on a closed channel".
    #[test]
    fn a_panicking_main_thread_closure_becomes_an_error_with_the_cause() {
        let e = super::guarded::<()>(|| panic!("Failed to wait for GPU to come idle")).unwrap_err();
        assert!(e.contains("Failed to wait for GPU to come idle"), "{e}");
        let e = super::guarded::<()>(|| panic!("{}", String::from("formatted"))).unwrap_err();
        assert!(e.contains("formatted"), "{e}");
        assert_eq!(super::guarded(|| Ok(7)), Ok(7));
        assert_eq!(
            super::guarded::<()>(|| Err("plain".into())),
            Err("plain".into())
        );
    }

    /// Pty input goes out in the order it was queued, however fast it arrives.
    #[tokio::test]
    async fn drain_sends_in_queue_order() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        for i in 0..1000u32 {
            tx.send(i.to_le_bytes().to_vec()).unwrap();
        }
        drop(tx);
        let got = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
        let g = got.clone();
        super::drain(rx, move |b| {
            let g = g.clone();
            async move {
                // Later items finish sooner if they ran concurrently.
                let i = u32::from_le_bytes(b.try_into().unwrap());
                tokio::task::yield_now().await;
                g.lock().push(i);
                true
            }
        })
        .await;
        assert_eq!(*got.lock(), (0..1000).collect::<Vec<_>>());
    }
}
