//! A person's message to an agent in a terminal (the dock, "send to agent"): typed only when the agent can take it,
//! and said to be sent only once it did.

use std::time::Duration;

use serde_json::Value;

use crate::agent::send::paste_frames;
use crate::host::HostFail;

/// The terminal of one agent, as [`deliver`] sees it.
pub(crate) trait Pane {
    async fn write(&self, bytes: &[u8]) -> Result<(), HostFail>;
    /// What the agent's hooks last reported (`state`, `state_started_at`, `prompt`); `None`: nothing.
    async fn status(&self) -> Option<Value>;
    /// This agent reports when it starts, so one that reported nothing is not there yet.
    async fn silence_means_not_ready(&self) -> bool;
}

#[derive(Debug)]
pub(crate) enum Refused {
    /// It asks for leave or for an answer: a paste and an Enter would give one.
    NeedsPerson,
    /// Its hooks are on and it has said nothing: it is starting, or waits for a sign-in.
    NotReady,
    /// The words were typed and the agent never said it got them.
    NotTaken,
    Host(HostFail),
}

/// How long an agent at rest gets to report the prompt it was given.
pub(crate) const TAKES_WITHIN: Duration = Duration::from_secs(6);
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// What of a status changes when a prompt is taken.
fn turn(status: &Value) -> [&Value; 3] {
    ["state", "state_started_at", "prompt"].map(|k| &status[k])
}

/// Paste `text` and press Enter. An agent at rest that reports to Atlas has to report it within `wait`, else the
/// words are not said to be sent. A turn that runs and a command of the agent (`/…`, `!…`) report nothing, and of an
/// agent that has reported nothing and need not have, nothing is known.
pub(crate) async fn deliver(pane: &impl Pane, text: &str, wait: Duration) -> Result<(), Refused> {
    let before = pane.status().await;
    let state = before.as_ref().and_then(|s| s["state"].as_str());
    match state {
        Some("blocked" | "waiting") => return Err(Refused::NeedsPerson),
        None if pane.silence_means_not_ready().await => return Err(Refused::NotReady),
        _ => {}
    }
    let (paste, enter) = paste_frames(text);
    if !paste.is_empty() {
        pane.write(&paste).await.map_err(Refused::Host)?;
        tokio::time::sleep(crate::agent::send::PASTE_SETTLE).await;
    }
    pane.write(enter).await.map_err(Refused::Host)?;
    let (Some(before), Some("idle" | "done")) = (&before, state) else {
        return Ok(());
    };
    if text.trim_start().starts_with(['/', '!']) {
        return Ok(());
    }
    let until = tokio::time::Instant::now() + wait;
    while tokio::time::Instant::now() < until {
        tokio::time::sleep(LOOK_EVERY).await;
        if pane
            .status()
            .await
            .is_some_and(|s| turn(&s) != turn(before))
        {
            return Ok(());
        }
    }
    Err(Refused::NotTaken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use serde_json::json;

    /// `on_enter`: what the hooks report once Enter was pressed (`None`: nothing new, the words went nowhere).
    struct Fake {
        status: Mutex<Option<Value>>,
        on_enter: Option<Value>,
        hooked: bool,
        typed: Mutex<Vec<u8>>,
    }

    impl Fake {
        fn new(state: Option<&str>, hooked: bool, on_enter: Option<&str>) -> Self {
            let status = |s: &str| json!({"state": s, "state_started_at": 2, "prompt": null});
            Self {
                status: Mutex::new(
                    state.map(|s| json!({"state": s, "state_started_at": 1, "prompt": null})),
                ),
                on_enter: on_enter.map(status),
                hooked,
                typed: Mutex::default(),
            }
        }

        async fn send(&self, text: &str) -> Result<(), Refused> {
            deliver(self, text, Duration::from_millis(300)).await
        }
    }

    impl Pane for Fake {
        async fn write(&self, bytes: &[u8]) -> Result<(), HostFail> {
            self.typed.lock().extend_from_slice(bytes);
            if bytes == b"\r"
                && let Some(s) = &self.on_enter
            {
                *self.status.lock() = Some(s.clone());
            }
            Ok(())
        }
        async fn status(&self) -> Option<Value> {
            self.status.lock().clone()
        }
        async fn silence_means_not_ready(&self) -> bool {
            self.hooked
        }
    }

    /// omp reports `idle` while its first-run screen is up: what is typed there is lost, and was shown as sent.
    #[tokio::test]
    async fn words_an_idle_agent_never_reports_are_not_said_to_be_sent() {
        let login = Fake::new(Some("idle"), true, None);
        assert!(matches!(login.send("hello").await, Err(Refused::NotTaken)));
    }

    #[tokio::test]
    async fn nothing_is_typed_into_an_agent_that_has_not_started_or_asks_something() {
        let starting = Fake::new(None, true, None);
        assert!(matches!(
            starting.send("hello").await,
            Err(Refused::NotReady)
        ));
        assert!(starting.typed.lock().is_empty());
        for state in ["blocked", "waiting"] {
            let asking = Fake::new(Some(state), true, None);
            assert!(matches!(
                asking.send("hello").await,
                Err(Refused::NeedsPerson)
            ));
            assert!(asking.typed.lock().is_empty(), "{state}");
        }
    }

    #[tokio::test]
    async fn words_are_sent_when_the_agent_takes_them_or_cannot_say() {
        let idle = Fake::new(Some("done"), true, Some("working"));
        assert!(idle.send("hello").await.is_ok());
        // A turn that runs queues what is typed and reports nothing for it.
        assert!(
            Fake::new(Some("working"), true, None)
                .send("hi")
                .await
                .is_ok()
        );
        // A command of the agent reports no prompt.
        assert!(
            Fake::new(Some("idle"), true, None)
                .send("/clear")
                .await
                .is_ok()
        );
        // No hooks: nothing is known, the words are typed.
        let plain = Fake::new(None, false, None);
        assert!(plain.send("hello").await.is_ok());
        assert!(plain.typed.lock().ends_with(b"\r"));
    }
}
