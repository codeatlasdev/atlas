//! A raw stream that is open and brings nothing while hostd says the program prints (#1573): the view would stay as
//! it is for good. It is judged only when such a word arrives, so an idle terminal wakes nothing.

use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::Notify;

use super::shared::Shared;

/// Bytes this close to the word about them are the ones it speaks of: the two travel on their own connections.
const TOGETHER: Duration = Duration::from_secs(2);
/// The program has printed this long with nothing arriving.
const AFTER: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Pumped {
    state: Mutex<State>,
    /// The reader drops its stream and opens another.
    pub(super) restart: Notify,
    /// The program had ended, and hostd gave the terminal a new one: the reader opens a stream of that.
    pub(super) returned: Notify,
}

#[derive(Default)]
struct State {
    last_bytes: Option<Instant>,
    silent_since: Option<Instant>,
    /// A new stream was asked for and nothing has come since.
    restarted: bool,
    told: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Fine,
    Restart,
    /// A new stream brought nothing either: the person is told.
    Stuck,
}

impl State {
    fn activity(&mut self, now: Instant) -> Verdict {
        if self
            .last_bytes
            .is_some_and(|b| now.saturating_duration_since(b) < TOGETHER)
        {
            self.silent_since = None;
            return Verdict::Fine;
        }
        let since = *self.silent_since.get_or_insert(now);
        if now.saturating_duration_since(since) < AFTER {
            return Verdict::Fine;
        }
        self.silent_since = Some(now);
        if !std::mem::replace(&mut self.restarted, true) {
            Verdict::Restart
        } else if !std::mem::replace(&mut self.told, true) {
            Verdict::Stuck
        } else {
            Verdict::Fine
        }
    }
}

impl Pumped {
    /// Bytes arrived. `true`: the page had been told the view was stuck.
    pub(super) fn heard(&self) -> bool {
        let mut s = self.state.lock();
        s.last_bytes = Some(Instant::now());
        s.silent_since = None;
        s.restarted = false;
        std::mem::take(&mut s.told)
    }
}

impl Shared {
    /// hostd says the program printed.
    pub(super) fn activity(&self) {
        let verdict = self.pumped.state.lock().activity(Instant::now());
        match verdict {
            Verdict::Fine => {}
            Verdict::Restart => {
                self.tell("cut");
                self.pumped.restart.notify_one();
            }
            Verdict::Stuck => self.tell("stream"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_stream_is_opened_again_then_said_and_a_printing_one_is_left_alone() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut s = State::default();
        // Once every ten seconds, its bytes just before the word about them: never doubted.
        for n in 0..5 {
            s.last_bytes = Some(at(n * 10_000));
            assert_eq!(s.activity(at(n * 10_000 + 5)), Verdict::Fine);
        }
        let t = 60_000;
        assert_eq!(s.activity(at(t)), Verdict::Fine);
        assert_eq!(s.activity(at(t + 1_000)), Verdict::Fine);
        assert_eq!(s.activity(at(t + 3_000)), Verdict::Restart);
        assert_eq!(s.activity(at(t + 6_000)), Verdict::Stuck);
        assert_eq!(s.activity(at(t + 9_000)), Verdict::Fine, "said once");
    }
}
