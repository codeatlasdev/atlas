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
//!     "max_per_window": 10,
//!     "escalation": { "after_min": 15, "order": ["m-1a2b3c4d"] }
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
//! * `escalation` (#1315, default none): on a server with members, a decision nobody answered in `after_min` minutes
//!   (1 to 1440) goes to the next person of `order` (member ids) who can answer it and has a channel, and at the end to
//!   the owner. With it, a card is offered to one person at a time (who asked for the work first); without it, to every
//!   person whose role can answer it at once. The card's own `card_timeout_minutes` still ends the wait.
//!
//! A member has a section of their own (`Member::notify`): the same file's `channels` and `quiet_hours`, laid over this
//! one for that person's messages ([`Policy::over`]). `window_min`, `max_per_window` and `escalation` stay the server's.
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

impl Channel {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Channel::Telegram => "telegram",
            Channel::Push => "push",
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation: Option<Escalation>,
}

/// `escalation`: see the module docs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Escalation {
    pub after_min: u32,
    /// Member ids, in the order they are asked. The owner is always asked last.
    #[serde(default)]
    pub order: Vec<String>,
}

/// The longest wait before a card goes to the next person: a day.
const ESCALATE_MIN_MAX: u32 = 1440;
/// The most people an escalation order names.
const ORDER_MAX: usize = 64;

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
        if let Some(e) = &self.escalation {
            if !(1..=ESCALATE_MIN_MAX).contains(&e.after_min) {
                return Err(format!(
                    "escalation.after_min is 1 to {ESCALATE_MIN_MAX} minutes"
                ));
            }
            let mut seen = std::collections::HashSet::new();
            if e.order.len() > ORDER_MAX
                || e.order.iter().any(|id| id.is_empty() || !seen.insert(id))
            {
                return Err(format!(
                    "escalation.order names each member once, at most {ORDER_MAX}"
                ));
            }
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

impl Policy {
    /// What a member may set for themselves: `channels` and `quiet_hours` only, checked like the server's.
    pub(crate) fn check_member(&self) -> Result<(), String> {
        if self.window_min.is_some() || self.max_per_window.is_some() || self.escalation.is_some() {
            return Err(
                "a member sets channels and quiet_hours; the window, the rate and the escalation are the server's"
                    .into(),
            );
        }
        self.check()
    }

    /// This server's section with a member's laid over it: the categories and the quiet hours they set win.
    pub(crate) fn over(&self, member: &Policy) -> Policy {
        let mut p = self.clone();
        p.channels.extend(member.channels.clone());
        if member.quiet_hours.is_some() {
            p.quiet_hours = member.quiet_hours.clone();
        }
        p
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

    /// These settings with `member`'s own `channels` and `quiet_hours` laid over them.
    pub(crate) fn over(&self, member: &Policy) -> Self {
        Self::of(self.policy.over(member))
    }

    /// How long a decision waits for one person before it goes to the next, and the order of the people (member ids).
    /// `None`: no escalation, as it was.
    pub(crate) fn escalation(&self) -> Option<(u64, &[String])> {
        self.policy
            .escalation
            .as_ref()
            .map(|e| (u64::from(e.after_min) * 60, e.order.as_slice()))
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

    /// When the quiet hours holding `category` at `now_s` end: the first minute that does not hold it.
    pub(crate) fn held_until(&self, category: Category, now_s: u64) -> Option<u64> {
        let minute = now_s - now_s % 60;
        (1..=1440)
            .map(|m| minute + m * 60)
            .find(|at| !self.holds(category, *at))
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
