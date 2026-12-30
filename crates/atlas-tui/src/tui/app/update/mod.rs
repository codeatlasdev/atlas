//! The TEA reducer: `update` routes every `Message` through the domain
//! reducers (`reduce_*`, one file each); the rest of this file is the state
//! helpers they share (toasts, sidebar events, update offer, paste).

mod clipboard;
mod effects;
mod logs;
mod manager_events;
mod nav;
mod palette;
mod services;
mod sessions;
mod shell;

use atlas_i18n::t;
use std::time::Instant;

use super::messages::Effect;
use super::{App, Layer, Message, ToastVariant};
use crate::runtime::note::Note;
use crate::runtime::service::ServiceState;
use crate::tui::widgets::events::{EventKind, SideEvent};

impl App {
    /// Apply one message. Each domain reducer takes the messages it owns and
    /// hands the rest back, so exactly one of them acts.
    pub fn update(&mut self, msg: Message) {
        let Some(msg) = self.reduce_shell(msg) else {
            return;
        };
        let Some(msg) = self.reduce_nav(msg) else {
            return;
        };
        let Some(msg) = self.reduce_palette(msg) else {
            return;
        };
        let Some(msg) = self.reduce_services(msg) else {
            return;
        };
        let Some(msg) = self.reduce_sessions(msg) else {
            return;
        };
        let leftover = self.reduce_logs(msg);
        debug_assert!(leftover.is_none(), "message handled by no reducer");
    }

    /// Route a bracketed paste to whichever text input is active; ignore otherwise.
    /// Text inputs are single-line, so newlines/control chars are dropped.
    pub(in crate::tui::app) fn apply_paste(&mut self, text: &str) {
        match &self.layer {
            Layer::CommandPalette => {
                self.palette_input
                    .extend(text.chars().filter(|c| !c.is_control()));
                self.palette_filtered = self.filter_palette();
                self.palette_selected = 0;
            }
            Layer::SessionAttached(label) => {
                // Raw to the session's stdin: newlines are meaningful here.
                let bytes = text.replace("\r\n", "\n").replace('\r', "\n").into_bytes();
                self.effects.push_back(Effect::SendSessionInput {
                    label: label.clone(),
                    bytes,
                });
            }
            Layer::Dashboard if self.logs.time_input.is_some() => {
                for c in text.chars().filter(|c| !c.is_control()) {
                    self.time_input(c);
                }
            }
            Layer::Dashboard if self.logs.log_searching => {
                self.logs
                    .log_search_input
                    .extend(text.chars().filter(|c| !c.is_control()));
                self.find_requery();
            }
            _ => {}
        }
    }

    /// Append a typed sidebar event (capped at 50).
    /// Sidebar event for a service entering `state` (reads the manager's facts as
    /// they are *before* the transition is applied).
    pub(in crate::tui::app) fn push_state_event(&mut self, name: &str, state: &ServiceState) {
        let done = self.manager.completed_ok(name);
        let paused_by = self.manager.paused_by(name);
        let ev = match state {
            ServiceState::Failed => {
                let why = self
                    .manager
                    .exit_code(name)
                    .map(|c| t!("tui_runtime_app_event_crashed", code = c))
                    .unwrap_or_else(|| t!("tui_runtime_app_event_failed"));
                Some((EventKind::Crash, why))
            }
            ServiceState::Unhealthy => Some((
                EventKind::Crash,
                self.manager
                    .service_note_coded(name)
                    .map(|n| n.render_line())
                    .unwrap_or_else(|| t!("tui_runtime_app_event_unhealthy")),
            )),
            ServiceState::Degraded => Some((
                EventKind::Alert,
                self.manager
                    .service_note_coded(name)
                    .map(|n| n.render_line())
                    .unwrap_or_else(|| t!("tui_runtime_app_event_degraded")),
            )),
            ServiceState::Running => {
                Some((EventKind::Started, t!("tui_runtime_app_event_running")))
            }
            ServiceState::Stopped if done => {
                Some((EventKind::Done, t!("tui_runtime_app_event_done")))
            }
            ServiceState::Stopped | ServiceState::Suspended => match paused_by {
                Some(by) => Some((EventKind::Paused(by), String::new())),
                None => Some((EventKind::Stopped, t!("tui_runtime_app_event_stopped"))),
            },
            _ => None,
        };
        if let Some((kind, text)) = ev {
            self.push_event(kind, name.to_string(), text);
        }
    }

    pub(crate) fn push_event(&mut self, kind: EventKind, subject: String, text: String) {
        let ts_ms = crate::runtime::clock::now_ms();
        if self.event_log.len() >= 50 {
            self.event_log.pop_front();
        }
        self.event_log.push_back(SideEvent {
            ts_ms,
            kind,
            subject,
            text,
        });
    }

    pub(crate) fn set_toast(&mut self, msg: impl Into<String>, variant: ToastVariant) {
        self.toast = Some((msg.into(), variant, Instant::now()));
    }

    /// Offer "update when you quit" for `version`: once per version per session,
    /// only after the splash and only when no other modal is open (otherwise it is
    /// retried on the next tick, i.e. queued). Already accepted → nothing to offer.
    pub(crate) fn offer_update(&mut self, version: String) {
        if !self.splash_done
            || self.update_on_exit
            || self.layer != Layer::Dashboard
            || self.update_announced.as_ref() == Some(&version)
        {
            return;
        }
        let body = if self.remote.is_some() {
            t!(
                "tui_runtime_app_update_offer_runner",
                version = version.as_str(),
                command = "atlas dev stop && atlas dev --detach"
            )
        } else {
            t!("tui_runtime_app_update_offer", version = version.as_str())
        };
        self.layer = Layer::Confirm {
            title: t!("tui_runtime_app_update_title"),
            body,
            on_confirm: Box::new(Message::UpdateOnExit(version.clone())),
        };
        self.update_announced = Some(version);
    }

    /// Open the service's URL. Not while a sibling service holds its port: that would open the sibling's app.
    pub(in crate::tui::app) fn open_service(&mut self, name: &str, port: Option<u16>) {
        let held = self
            .manager
            .port_conflict(name)
            .filter(|c| c.service.is_some())
            .zip(port);
        if let Some((conflict, port)) = held {
            self.set_toast(conflict.note(port).render(), ToastVariant::Error);
            return;
        }
        crate::runtime::manager::ServiceManager::open_url(&self.service_open_url(name, port));
        self.set_toast(
            t!("tui_runtime_app_toast_opening", name = name),
            ToastVariant::Progress,
        );
    }

    /// URL for an `open_key` service: `open_url` from atlas.yaml wins, otherwise the service's address
    /// (`ProjectConfig::address`), with the runtime's `port` (an `ATLAS_PORT_OFFSET` or a live port beats the file).
    pub(in crate::tui::app) fn service_open_url(&self, name: &str, port: Option<u16>) -> String {
        let def = self.config.services.get(name);
        if let Some(u) = def
            .and_then(|d| d.open_url.clone())
            .filter(|u| !u.is_empty())
        {
            return u;
        }
        self.config
            .address_scope()
            .address(name, port)
            .url
            .unwrap_or_else(|| "http://localhost".to_string())
    }
}

/// Map an engine note to a sidebar event kind, by its code, never by its words (the words are in the display
/// language). The kinds are the ones the English words used to pick: a wait is `Waiting`, a crash, a hang and a
/// spent restart budget are `Crash`, a service that finished is `Done`, everything about restarting is `Restart`,
/// the rest is `Info`. A note without a code (an older runner) is `Info`.
pub(in crate::tui::app) fn classify_note(note: &Note) -> EventKind {
    match note.code.as_str() {
        "sched.waiting_dep" => EventKind::Waiting,
        "sched.gave_up" | "sched.crashed_restart" | "health.hang" | "health.hang_restarting" => {
            EventKind::Crash
        }
        "sched.completed" | "sched.exited_cleanly" => EventKind::Done,
        "sched.stable"
        | "sched.restarting"
        | "sched.exited_restart"
        | "health.hang_spent"
        | "memory.restarting"
        | "memory.stopped" => EventKind::Restart,
        _ => EventKind::Info,
    }
}
