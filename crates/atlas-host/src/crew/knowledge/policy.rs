//! The write policy of organization memory: what a record an agent writes becomes, per scope kind. Its own file
//! (`knowledge/policy.json`), not a section of the crew's policy file: that one refuses keys it does not know, so a hostd
//! rolled back one version would read it as unreadable and hold every tool call. This file is one that hostd never opens.
//!
//! ```json
//! { "version": 1, "write": { "crew": "review", "team": "review", "project": "review", "crewmate": "allow" }, "ttl_days": 90 }
//! ```
//!
//! `allow` makes an agent's record active at once, `review` makes it pending until the owner approves it, `deny` refuses
//! it with a reason the agent reads. A key left out takes the default (`crewmate` allow, the others review). A task that
//! a stranger's text started never makes an active record, whatever this says ([`Policy::outcome`]).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::record::Status;
use super::scope::Kind;

pub(crate) const VERSION: u32 = 1;
/// How long an agent's record lives unless it asks for less, in days.
pub(crate) const DEFAULT_TTL_DAYS: u32 = 90;
pub(crate) const MAX_TTL_DAYS: u32 = 365;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    Allow,
    Review,
    Deny,
}

impl Mode {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "allow" => Some(Self::Allow),
            "review" => Some(Self::Review),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// What a write becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Store(Status),
    Refuse,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Policy {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub write: Write,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_days: Option<u32>,
}

fn version() -> u32 {
    VERSION
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Write {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crew: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crewmate: Option<Mode>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            version: VERSION,
            write: Write::default(),
            ttl_days: None,
        }
    }
}

impl Policy {
    /// What an unreadable file means: nothing becomes active unreviewed.
    pub(crate) fn fail_closed() -> Self {
        let review = Some(Mode::Review);
        Self {
            version: VERSION,
            write: Write {
                crew: review,
                team: review,
                project: review,
                crewmate: review,
            },
            ttl_days: None,
        }
    }

    pub(crate) fn mode(&self, kind: Kind) -> Mode {
        let set = match kind {
            Kind::Crew => self.write.crew,
            Kind::Team => self.write.team,
            Kind::Project => self.write.project,
            Kind::Crewmate => self.write.crewmate,
        };
        set.unwrap_or(match kind {
            Kind::Crewmate => Mode::Allow,
            _ => Mode::Review,
        })
    }

    pub(crate) fn ttl_days(&self) -> u32 {
        self.ttl_days.unwrap_or(DEFAULT_TTL_DAYS)
    }

    /// What a record of `kind` written by a task becomes. `tainted`: a stranger's text started the task (or one it
    /// derives from): `allow` is `review` for it.
    pub(crate) fn outcome(&self, kind: Kind, tainted: bool) -> Outcome {
        match (self.mode(kind), tainted) {
            (Mode::Deny, _) => Outcome::Refuse,
            (Mode::Allow, false) => Outcome::Store(Status::Active),
            _ => Outcome::Store(Status::Pending),
        }
    }

    /// Whether an agent may write to any of `kinds`: the sentence about `knowledge_add` is left out of a prompt when not.
    pub(crate) fn writable(&self, kinds: impl IntoIterator<Item = Kind>) -> bool {
        kinds.into_iter().any(|k| self.mode(k) != Mode::Deny)
    }

    /// The whole policy with every default filled in: what the owner's clients read.
    pub(crate) fn effective(&self) -> Value {
        let mut write = serde_json::Map::new();
        for k in Kind::ALL {
            write.insert(k.name().into(), json!(self.mode(k)));
        }
        json!({"write": write, "ttl_days": self.ttl_days()})
    }

    /// `change` applied: `{write?: {<kind>: allow|review|deny}, ttl_days?: 1..=365}`.
    pub(crate) fn changed(&self, change: &Value) -> Result<Self, (&'static str, String)> {
        let mut next = self.clone();
        if let Some(w) = change.get("write").filter(|w| !w.is_null()) {
            let w = w.as_object().ok_or((
                "write",
                "write is an object of scope kind to allow, review or deny".to_string(),
            ))?;
            for (kind, mode) in w {
                let kind =
                    Kind::parse(kind).ok_or(("write", format!("{kind:?} is not a scope kind")))?;
                let mode = mode
                    .as_str()
                    .and_then(Mode::parse)
                    .ok_or(("write", "a mode is allow, review or deny".to_string()))?;
                let slot = match kind {
                    Kind::Crew => &mut next.write.crew,
                    Kind::Team => &mut next.write.team,
                    Kind::Project => &mut next.write.project,
                    Kind::Crewmate => &mut next.write.crewmate,
                };
                *slot = Some(mode);
            }
        }
        if let Some(t) = change.get("ttl_days").filter(|t| !t.is_null()) {
            let days = t
                .as_u64()
                .filter(|d| (1..=u64::from(MAX_TTL_DAYS)).contains(d))
                .ok_or(("ttl_days", format!("ttl_days is 1 to {MAX_TTL_DAYS}")))?;
            next.ttl_days = Some(days as u32);
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_make_an_own_note_active_and_a_shared_one_wait() {
        let p = Policy::default();
        assert_eq!(
            p.outcome(Kind::Crewmate, false),
            Outcome::Store(Status::Active)
        );
        for k in [Kind::Crew, Kind::Team, Kind::Project] {
            assert_eq!(
                p.outcome(k, false),
                Outcome::Store(Status::Pending),
                "{k:?}"
            );
        }
    }

    // A stranger's text is never trusted by a setting: allow is review for it, deny stays deny.
    #[test]
    fn a_tainted_task_never_makes_an_active_record() {
        let mut p = Policy::default();
        p.write.crew = Some(Mode::Allow);
        p.write.team = Some(Mode::Deny);
        for k in Kind::ALL {
            let o = p.outcome(k, true);
            assert_ne!(o, Outcome::Store(Status::Active), "{k:?}");
        }
        assert_eq!(p.outcome(Kind::Team, true), Outcome::Refuse);
    }

    #[test]
    fn a_change_is_validated_and_merged() {
        let p = Policy::default();
        let next = p
            .changed(&json!({"write": {"crew": "allow"}, "ttl_days": 30}))
            .unwrap();
        assert_eq!(next.mode(Kind::Crew), Mode::Allow);
        assert_eq!(next.mode(Kind::Team), Mode::Review);
        assert_eq!(next.ttl_days(), 30);
        let again = next.changed(&json!({"write": {"team": "deny"}})).unwrap();
        assert_eq!(
            again.mode(Kind::Crew),
            Mode::Allow,
            "what the change does not name stays"
        );
        for bad in [
            json!({"write": {"galaxy": "allow"}}),
            json!({"write": {"crew": "maybe"}}),
            json!({"write": []}),
            json!({"ttl_days": 0}),
            json!({"ttl_days": 366}),
            json!({"ttl_days": "x"}),
        ] {
            assert!(p.changed(&bad).is_err(), "{bad}");
        }
    }
}
