//! The `notify` section of the crew's policy file (`<hostd dir>/crew/policy/crew.json`): who hears what.
//!
//! ```json
//! {
//!   "version": 1,
//!   "rules": [],
//!   "notify": {
//!     "channels": { "done": ["telegram"], "failed": ["telegram", "push"] },
//!     "quiet_hours": { "from": "22:00", "to": "07:00", "tz": "America/Sao_Paulo", "hold": ["done", "digest"] },
//!     "window_min": 1,
//!     "max_per_window": 10
//!   }
//! }
//! ```
//!
//! Everything is optional; what is left out is [`Settings`]'s default, which is what hostd did before the section
//! existed plus the two things it did not (failures push, parked cards and `ask_user` notify).
//!
//! * `channels`: per category (`done`, `quiet`, `failed`, `needs_you`, `budget`, `digest`, `people`) the channels that hear a
//!   report: `telegram`, `push`. `[]` says nobody (the default of `quiet`). `needs_you` and `failed` keep at least one
//!   channel: a decision or a failure nobody hears is a stuck crew.
//! * `quiet_hours`: between `from` and `to` (`HH:MM` on the clock of `tz`, an IANA name, UTC when left out) the
//!   categories in `hold` (default `done` and `digest`) are held and delivered when the hours end, one message per
//!   key. `needs_you` is never held, and `hold` cannot name it.
//! * `window_min`: the burst window, 1 to 60 minutes (default 1). Reports of one key inside it are one message with a
//!   count.
//! * `max_per_window`: how many messages one crewmate may send per window (default 10, `needs_you` excepted); the
//!   reports past it wait for the window to end and are delivered as one message per key.
//!
//! The section is read when it is needed, apart from the rules: a section that cannot be used is reported by
//! `crew_policy_get` (`notify_error`) and the defaults apply, and a tool call is never held because of it.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::Category;

/// Where a report is delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Channel {
    Telegram,
    Push,
}

/// `quiet_hours`: see the module docs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuietHours {
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    /// The categories held while the hours last. Absent: [`HOLD`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Vec<Category>>,
}

/// The `notify` section as a file holds it. Every field is optional: [`Settings`] fills in the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub channels: BTreeMap<Category, Vec<Channel>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_min: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_per_window: Option<u32>,
}

/// The burst window when the file names none: a minute.
pub(crate) const WINDOW_MIN: u32 = 1;
/// The longest burst window.
const WINDOW_MIN_MAX: u32 = 60;
/// Messages per crewmate per window when the file names none.
pub(crate) const MAX_PER_WINDOW: u32 = 10;
/// The most messages per window a file may allow.
const MAX_PER_WINDOW_MAX: u32 = 1000;
/// What quiet hours hold when the file names none.
const HOLD: [Category; 2] = [Category::Done, Category::Digest];

impl Policy {
    /// Check a section before hostd stores it: what [`Settings::of`] would have to guess at is refused.
    pub(crate) fn check(&self) -> Result<(), String> {
        for category in [Category::NeedsYou, Category::Failed] {
            if self.channels.get(&category).is_some_and(Vec::is_empty) {
                return Err(format!(
                    "channels.{} keeps at least one channel: a {} nobody hears is a stuck crew",
                    category.name(),
                    if category == Category::NeedsYou {
                        "decision"
                    } else {
                        "failure"
                    }
                ));
            }
        }
        if let Some(w) = self.window_min
            && !(1..=WINDOW_MIN_MAX).contains(&w)
        {
            return Err(format!("window_min is 1 to {WINDOW_MIN_MAX} minutes"));
        }
        if let Some(m) = self.max_per_window
            && !(1..=MAX_PER_WINDOW_MAX).contains(&m)
        {
            return Err(format!("max_per_window is 1 to {MAX_PER_WINDOW_MAX}"));
        }
        if let Some(q) = &self.quiet_hours {
            let (from, to) = (clock(&q.from, "from")?, clock(&q.to, "to")?);
            if from == to {
                return Err("quiet_hours: from and to are the same minute, so it would hold nothing or everything".into());
            }
            if let Some(tz) = &q.tz {
                crate::crew::schedule::validate_tz(tz).map_err(|e| format!("quiet_hours: {e}"))?;
            }
            if q.hold
                .as_ref()
                .is_some_and(|h| h.contains(&Category::NeedsYou))
            {
                return Err(
                    "quiet_hours.hold cannot name needs_you: a decision is never held".into(),
                );
            }
        }
        Ok(())
    }
}

/// `HH:MM` as minutes since midnight.
fn clock(text: &str, field: &str) -> Result<u32, String> {
    let bad = || format!("quiet_hours.{field} is HH:MM (00:00 to 23:59), not {text:?}");
    let (h, m) = text.split_once(':').ok_or_else(bad)?;
    let digits = |s: &str, len: std::ops::RangeInclusive<usize>| {
        len.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
    };
    if !digits(h, 1..=2) || !digits(m, 2..=2) {
        return Err(bad());
    }
    let (h, m): (u32, u32) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if h > 23 || m > 59 {
        return Err(bad());
    }
    Ok(h * 60 + m)
}

/// A [`Policy`] with its defaults filled in: what the notifier reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    policy: Policy,
}

impl Default for Settings {
    fn default() -> Self {
        Self::of(Policy::default())
    }
}

impl Settings {
    pub(crate) fn of(policy: Policy) -> Self {
        Self { policy }
    }

    /// The channels that hear a report of `category`.
    ///
    /// The default is what hostd did before this section (done and failed to Telegram, done and approvals to push)
    /// plus failures to push and the cards of a task that waits for a person to both. A `quiet` run reaches nobody.
    pub(crate) fn channels(&self, category: Category) -> Vec<Channel> {
        if let Some(c) = self.policy.channels.get(&category) {
            return c.clone();
        }
        match category {
            Category::Quiet => vec![],
            Category::Digest => vec![Channel::Telegram],
            Category::Done
            | Category::Failed
            | Category::NeedsYou
            | Category::Budget
            | Category::People => {
                vec![Channel::Telegram, Channel::Push]
            }
        }
    }

    /// The burst window in seconds.
    pub(crate) fn window_s(&self) -> u64 {
        u64::from(self.window_min()) * 60
    }

    pub(crate) fn window_min(&self) -> u32 {
        self.policy.window_min.unwrap_or(WINDOW_MIN)
    }

    /// Messages one crewmate may send per window.
    pub(crate) fn max_per_window(&self) -> usize {
        self.policy.max_per_window.unwrap_or(MAX_PER_WINDOW) as usize
    }

    /// Whether quiet hours hold a report of `category` at `now_s` (unix seconds). `needs_you` never.
    pub(crate) fn holds(&self, category: Category, now_s: u64) -> bool {
        if category == Category::NeedsYou {
            return false;
        }
        let Some(q) = &self.policy.quiet_hours else {
            return false;
        };
        if !q.hold.as_deref().unwrap_or(&HOLD).contains(&category) {
            return false;
        }
        // A section that was not checked (a file edited by hand) holds nothing rather than everything.
        let (Ok(from), Ok(to)) = (clock(&q.from, "from"), clock(&q.to, "to")) else {
            return false;
        };
        let zone =
            q.tz.as_deref()
                .and_then(atlas_core::time::zone)
                .unwrap_or(jiff::tz::TimeZone::UTC);
        let Ok(at) = Timestamp::from_second(now_s as i64) else {
            return false;
        };
        let local = at.to_zoned_datetime(zone);
        let now = local.hour() as u32 * 60 + local.minute() as u32;
        if from < to {
            (from..to).contains(&now)
        } else {
            now >= from || now < to
        }
    }
}
