//! A run whose engine goes quiet is looked at, not waited on for ever.
//!
//! The check before a task starts (`engine_login::gate`) keeps most tasks off an engine that is not signed in, but an
//! engine can still sit in an interactive screen that waits for keys (omp's first-run wizard, a login picker after
//! its token expired mid-day): it sends no event, and the task showed "Thinking" until its owner pressed Stop. A
//! [`Watch`] counts the time since the engine's last event (a hook call, a tool call, a piece of the reply) and says
//! when to act:
//!
//! * after [`SIGNIN_CHECK_AFTER`] of silence a terminal run's screen is read: when it is the engine's own sign-in screen
//!   (`engine_login::on_login_screen`) the task ends at once as `crew.engine.needs_signin`, the same failure the check
//!   before the start gives. Re-read every [`LOOK_EVERY`] while the silence lasts.
//! * after [`STALL_AFTER`] of silence (no run event and no piece of reply: `RunLog::last_activity`) of a task that runs and
//!   waits for nobody, [`tell_stalls`] gives it one `stalled` run event (`crew::run_events`), whichever way it runs:
//!   a client says "no answer for 2 min" with Stop and the terminal beside it instead of a spinner. It is never a
//!   failure: the next event of the task is the proof that it moved again.
//!
//! The numbers: omp, claude and codex answer `--version` in under 0.2 s and a one-word turn sends its first event in 5 to 6 s
//! (measured 2026-12-16 on omp 19.6.1 and claude 2.1.340), so 15 s of nothing is already three times a whole turn;
//! a long reasoning step with no tool call in between can run past a minute, so the stall is told at two.

use std::time::{Duration, Instant};

use crate::crew::run_events::RunEvent;
use crate::crew::store::TaskState;
use crate::server::Hub;

/// Silence after which a terminal run's screen is read for the engine's sign-in screen.
pub(super) const SIGNIN_CHECK_AFTER: Duration = Duration::from_secs(15);
/// Silence after which a run is told as `stalled`.
pub(super) const STALL_AFTER: Duration = Duration::from_secs(120);
/// How often a run that stays quiet is looked at again.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// Test-only: shortened `(SIGNIN_CHECK_AFTER, STALL_AFTER, LOOK_EVERY)`, for the hostd of the test that sets it.
#[cfg(test)]
pub(crate) static TEST_TIMING: crate::crew::test_scope::PerRuntime<(Duration, Duration, Duration)> =
    crate::crew::test_scope::PerRuntime::new();

fn timing() -> (Duration, Duration, Duration) {
    #[cfg(test)]
    if let Some(t) = TEST_TIMING.get() {
        return t;
    }
    (SIGNIN_CHECK_AFTER, STALL_AFTER, LOOK_EVERY)
}

/// What to do now about a quiet run.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Poll {
    /// Read the screen for the engine's sign-in screen.
    pub look: bool,
    /// Tell the run as stalled: seconds of silence. At most once per silence.
    pub stalled: Option<u64>,
}

pub(super) struct Watch {
    quiet_since: Instant,
    last_look: Instant,
    stalled: bool,
    timing: (Duration, Duration, Duration),
}

impl Watch {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        Self {
            quiet_since: now,
            last_look: now,
            stalled: false,
            timing: timing(),
        }
    }

    /// The engine sent something: the silence starts over.
    pub(super) fn touch(&mut self) {
        self.touch_at(Instant::now());
    }

    pub(super) fn touch_at(&mut self, now: Instant) {
        self.quiet_since = now;
        self.last_look = now;
        self.stalled = false;
    }

    pub(super) fn poll(&mut self) -> Poll {
        self.poll_at(Instant::now())
    }

    fn poll_at(&mut self, now: Instant) -> Poll {
        let (look_after, stall_after, every) = self.timing;
        let quiet = now.saturating_duration_since(self.quiet_since);
        let mut p = Poll::default();
        if quiet >= look_after && now.saturating_duration_since(self.last_look) >= every {
            self.last_look = now;
            p.look = true;
        }
        if quiet >= stall_after && !self.stalled {
            self.stalled = true;
            p.stalled = Some(quiet.as_secs());
        }
        p
    }
}

/// Runs beside a task for as long as it lives (`run_one` drops it with the run): tells the task as `stalled` once per
/// silence. Only a task that is running and waits for nobody can stall: one parked on a card, held on a call or a
/// question, or still queued is not quiet, it is waiting.
pub(super) async fn tell_stalls(hub: &Hub, crewmate_id: &str, task_id: &str) {
    let mut watch = Watch::new();
    let every = watch.timing.2;
    let mut seen = None;
    let mut told = false;
    loop {
        tokio::time::sleep(every).await;
        let last = hub.crew.runs.last_activity(task_id);
        if last != seen {
            seen = last;
            if let Some(at) = last {
                watch.touch_at(at);
            }
            // Heard again after it was told as stalled: a piece of reply is no run event, so say it moved.
            if told {
                told = false;
                hub.crew.runs.emit(
                    hub,
                    crewmate_id,
                    task_id,
                    RunEvent::Phase {
                        phase: "running",
                        on: None,
                    },
                );
            }
        }
        let Some(secs) = watch.poll().stalled else {
            continue;
        };
        let running = hub
            .crew
            .store
            .task(crewmate_id, task_id)
            .is_some_and(|t| t.state == TaskState::Running && t.run.waiting_on.is_none());
        if running {
            told = true;
            hub.crew
                .runs
                .emit(hub, crewmate_id, task_id, RunEvent::Stalled { secs });
        } else {
            watch.touch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    // A run that talks is never looked at; one that goes quiet is looked at after the first threshold (and again every
    // LOOK_EVERY) and told as stalled once after the second; the next event starts the silence over, so a later
    // silence is told again. A virtual clock: no sleeping.
    #[test]
    fn silence_is_looked_at_then_told_once_and_an_event_starts_it_over() {
        let t0 = Instant::now();
        let mut w = Watch::new();
        w.timing = (15 * S, 120 * S, 5 * S);
        w.touch_at(t0);
        assert_eq!(w.poll_at(t0 + 14 * S), Poll::default());
        assert_eq!(
            w.poll_at(t0 + 15 * S),
            Poll {
                look: true,
                stalled: None
            }
        );
        assert_eq!(
            w.poll_at(t0 + 17 * S),
            Poll::default(),
            "not again before LOOK_EVERY"
        );
        assert!(w.poll_at(t0 + 20 * S).look);
        let p = w.poll_at(t0 + 120 * S);
        assert_eq!(p.stalled, Some(120));
        assert_eq!(
            w.poll_at(t0 + 130 * S).stalled,
            None,
            "told once per silence"
        );
        w.touch_at(t0 + 131 * S);
        assert_eq!(
            w.poll_at(t0 + 140 * S),
            Poll::default(),
            "an event starts it over"
        );
        assert_eq!(
            w.poll_at(t0 + 251 * S).stalled,
            Some(120),
            "the next silence is told again"
        );
    }
}
