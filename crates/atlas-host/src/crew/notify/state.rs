//! What the notifier remembers between reports: which ones are held for quiet hours, which keys are inside their
//! burst window, how many messages each crewmate sent lately and when a phone was last pushed. Pure: the time of every
//! call comes in as an argument, so a test drives it with a number.

use std::collections::{HashMap, VecDeque};

use super::policy::Settings;
use super::{Category, Report};
use crate::crew::ended::Cause;

/// Why a message stands for more than one report.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Span {
    /// They arrived inside one burst window.
    Window,
    /// Quiet hours held them.
    Held,
}

/// A report to deliver and how many reports of its key it stands for (`count > 1`: one message with a count).
pub(super) struct Out {
    pub report: Report,
    pub count: u32,
    pub span: Span,
    /// The tasks the message stands for, each with why it failed (`crew::ended`): all of them are told it went.
    pub covered: Vec<(String, Option<Cause>)>,
}

impl Out {
    pub(super) fn of(
        report: Report,
        count: u32,
        span: Span,
        mut covered: Vec<(String, Option<Cause>)>,
    ) -> Self {
        if covered.is_empty() {
            covered.push(covers(&report));
        }
        Self {
            report,
            count,
            span,
            covered,
        }
    }
}

fn covers(r: &Report) -> (String, Option<Cause>) {
    (r.task_id.clone(), r.cause())
}

/// What came in for one key since its window opened.
struct Window {
    start: u64,
    /// The report that opened the window went out at once; the others are counted into `folded`.
    first_sent: bool,
    folded: u32,
    last: Option<Report>,
    covered: Vec<(String, Option<Cause>)>,
}

/// Reports of one key held by quiet hours.
struct Held {
    report: Report,
    count: u32,
    covered: Vec<(String, Option<Cause>)>,
}

/// After a push, how long the next one of the same kind to the same crewmate waits (what `agents::push` does per pane).
pub(super) const PUSH_COOLDOWN_S: u64 = 30;

#[derive(Default)]
pub(super) struct State {
    windows: HashMap<(Category, String), Window>,
    held: HashMap<(Category, String), Held>,
    sent: HashMap<String, VecDeque<u64>>,
    pushed: HashMap<(String, &'static str), u64>,
}

impl State {
    /// What to deliver now for `report` arriving at `now`.
    ///
    /// 1. A category nobody is told about delivers nothing (a quiet run).
    /// 2. Quiet hours hold it (never an [urgent](Report::urgent) one): one entry per key, delivered by [`State::due`]
    ///    when they end.
    /// 3. An urgent report goes out unless the same key already went out inside its window (a replay).
    /// 4. The first report of a key goes out at once and opens its window; the rest of the window is counted, and
    ///    [`State::due`] delivers one message with the count when it ends. A crewmate past its rate limit has the
    ///    first report of a key counted too, so a burst across keys is one message per key and never lost.
    pub(super) fn admit(&mut self, s: &Settings, report: Report, now: u64) -> Vec<Out> {
        let category = report.category;
        if s.channels(category).is_empty() {
            return vec![];
        }
        let urgent = report.urgent();
        let key = (category, report.key.clone());
        if !urgent && s.holds(category, now) {
            let held = self.held.entry(key).or_insert_with(|| Held {
                report: report.clone(),
                count: 0,
                covered: vec![],
            });
            held.count += 1;
            held.covered.push(covers(&report));
            held.report = report;
            return vec![];
        }
        let mut out = vec![];
        // A window the clock has passed ends here even if nothing has swept it yet.
        if self
            .windows
            .get(&key)
            .is_some_and(|w| now >= w.start + s.window_s())
        {
            out.extend(self.windows.remove(&key).and_then(|w| w.into_out()));
        }
        if let Some(w) = self.windows.get_mut(&key) {
            // A decision is told once per key and window: the same card again is a replay, not news.
            if !urgent {
                w.folded += 1;
                w.covered.push(covers(&report));
                w.last = Some(report);
            }
            return out;
        }
        if urgent {
            self.windows.insert(key, Window::opened(now, true));
            self.note_sent(&report.crewmate_id, now, s);
            out.push(Out::of(report, 1, Span::Window, vec![]));
            return out;
        }
        if self.rate_full(&report.crewmate_id, s, now) {
            let mut w = Window::opened(now, false);
            w.folded = 1;
            w.covered.push(covers(&report));
            w.last = Some(report);
            self.windows.insert(key, w);
            return out;
        }
        self.note_sent(&report.crewmate_id, now, s);
        self.windows.insert(key, Window::opened(now, true));
        out.push(Out::of(report, 1, Span::Window, vec![]));
        out
    }

    /// What is due at `now`: a window that ended with reports counted into it, and the held reports whose quiet hours
    /// are over.
    pub(super) fn due(&mut self, s: &Settings, now: u64) -> Vec<Out> {
        let window = s.window_s();
        let ended: Vec<_> = self
            .windows
            .iter()
            .filter(|(_, w)| now >= w.start + window)
            .map(|(k, _)| k.clone())
            .collect();
        let mut out = vec![];
        for key in ended {
            if let Some(o) = self.windows.remove(&key).and_then(|w| w.into_out()) {
                self.note_sent(&o.report.crewmate_id, now, s);
                out.push(o);
            }
        }
        let released: Vec<_> = self
            .held
            .keys()
            .filter(|(c, _)| !s.holds(*c, now))
            .cloned()
            .collect();
        for key in released {
            if let Some(h) = self.held.remove(&key) {
                self.note_sent(&h.report.crewmate_id, now, s);
                out.push(Out::of(h.report, h.count, Span::Held, h.covered));
            }
        }
        out
    }

    /// Whether a push of `kind` for `crewmate` may go out at `now`; records it when it may.
    pub(super) fn push_allowed(&mut self, crewmate: &str, kind: &'static str, now: u64) -> bool {
        let last = self.pushed.get(&(crewmate.to_string(), kind)).copied();
        if last.is_some_and(|l| now < l + PUSH_COOLDOWN_S) {
            return false;
        }
        self.pushed.insert((crewmate.to_string(), kind), now);
        // A crewmate that is gone from the table is not remembered forever.
        self.pushed.retain(|_, l| now < *l + PUSH_COOLDOWN_S);
        true
    }

    fn rate_full(&mut self, crewmate: &str, s: &Settings, now: u64) -> bool {
        let since = now.saturating_sub(s.window_s());
        let sent = self.sent.entry(crewmate.to_string()).or_default();
        while sent.front().is_some_and(|t| *t <= since) {
            sent.pop_front();
        }
        sent.len() >= s.max_per_window()
    }

    fn note_sent(&mut self, crewmate: &str, now: u64, s: &Settings) {
        let sent = self.sent.entry(crewmate.to_string()).or_default();
        sent.push_back(now);
        // Only the messages inside the window count, and never more than the limit needs.
        let since = now.saturating_sub(s.window_s());
        while sent.front().is_some_and(|t| *t <= since) || sent.len() > s.max_per_window() {
            sent.pop_front();
        }
    }
}

#[cfg(all(test, unix))]
impl State {
    /// How many reports are counted into open windows, and how many keys quiet hours hold.
    pub(super) fn waiting(&self) -> (u32, usize) {
        (
            self.windows.values().map(|w| w.folded).sum(),
            self.held.len(),
        )
    }
}

impl Window {
    fn opened(start: u64, first_sent: bool) -> Self {
        Self {
            start,
            first_sent,
            folded: 0,
            last: None,
            covered: vec![],
        }
    }

    /// The message for what was counted into the window, `None` when nothing was: the first report that opened it
    /// was the whole story.
    fn into_out(self) -> Option<Out> {
        let report = self.last?;
        Some(Out::of(
            report,
            self.folded + u32::from(self.first_sent),
            Span::Window,
            self.covered,
        ))
    }
}
