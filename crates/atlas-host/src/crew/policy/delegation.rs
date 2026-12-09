//! Who may delegate to whom (#694, W2): the `delegation` section of the crew's policy file.
//!
//! ```json
//! { "version": 1, "rules": [],
//!   "delegation": {
//!     "rules": [
//!       { "id": "builder-to-reviewer", "from": "k3j9x2", "to": "p8q1w5", "effect": "allow" },
//!       { "id": "nobody-asks-ops", "from": "*", "to": "m4n7b6", "effect": "deny", "reason": "ops takes work from people" }
//!     ],
//!     "max_per_hour": 20 } }
//! ```
//!
//! * `from` and `to` are crewmate **ids** or `*` (anyone). Never names: a crewmate can rename itself (`set_profile`),
//!   and a rule that an agent can make itself match is no rule. A client shows the name; the file holds the id.
//! * `effect`: `allow` (the delegation runs), `hold` (the owner approves it with a card: what no rule says) or `deny`
//!   (refused, the agent reads the reason). **The most restrictive matching rule wins**, as in the policy rules (deny,
//!   then hold, then allow). A pair no rule names is held: the default of open question Q4.
//! * `max_per_hour`: delegations one crewmate may make in an hour, held ones included ([`DEFAULT_MAX_PER_HOUR`] when left
//!   out): the bound on a loop or a prompt-injected agent that fills the owner's inbox with cards.
//!
//! Read from the crew's file only. A crew file that exists and cannot be used holds every delegation
//! ([`PolicyStore::delegation`](super::PolicyStore::delegation) fails closed), like the rules do.

use serde::{Deserialize, Serialize};

use super::Effect;

/// Pair rules one file holds, and the longest text in a field: the file is read on every delegation.
pub(crate) const MAX_PAIRS: usize = 200;
const MAX_TEXT: usize = 2000;
const MAX_ID: usize = 64;
/// Delegations one crewmate may make in an hour when the file says nothing.
pub(crate) const DEFAULT_MAX_PER_HOUR: u32 = 20;
/// The most `max_per_hour` may be: a limit, not a switch off.
pub(crate) const MAX_PER_HOUR: u32 = 1000;
/// `from` or `to`: any crewmate.
pub(crate) const ANY: &str = "*";

/// The `delegation` section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Delegation {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Pair>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_per_hour: Option<u32>,
}

/// One rule about a pair: crewmate `from` may (or may not) hand work to crewmate `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pair {
    pub id: String,
    pub from: String,
    pub to: String,
    pub effect: Effect,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

/// What the policy says about one delegation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decision {
    pub effect: Effect,
    /// The rule that decided; `None` for the default (held: no rule names the pair).
    pub rule: Option<String>,
    /// What the agent or the owner reads: the rule's reason, or a sentence naming it.
    pub reason: String,
}

impl Delegation {
    /// Whether the section says nothing (it is not stored then).
    pub(crate) fn is_empty(&self) -> bool {
        *self == Delegation::default()
    }

    /// The hourly cap in force.
    pub(crate) fn per_hour(&self) -> u32 {
        self.max_per_hour.unwrap_or(DEFAULT_MAX_PER_HOUR)
    }

    /// Check the section before hostd stores it.
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.rules.len() > MAX_PAIRS {
            return Err(format!("at most {MAX_PAIRS} rules"));
        }
        if let Some(n) = self.max_per_hour
            && !(1..=MAX_PER_HOUR).contains(&n)
        {
            return Err(format!("max_per_hour is 1 to {MAX_PER_HOUR}"));
        }
        let mut seen = std::collections::HashSet::new();
        for (i, p) in self.rules.iter().enumerate() {
            p.check()
                .map_err(|e| format!("rule {} ({:?}): {e}", i + 1, p.id))?;
            if !seen.insert(p.id.as_str()) {
                return Err(format!("rule {}: the id {:?} is used twice", i + 1, p.id));
            }
        }
        Ok(())
    }

    /// What the policy says about `from` handing work to `to` (crewmate ids).
    pub(crate) fn decide(&self, from: &str, to: &str) -> Decision {
        let named = |want: &str, id: &str| want == ANY || want == id;
        let hit = self
            .rules
            .iter()
            .filter(|p| named(&p.from, from) && named(&p.to, to))
            // The first of the most restrictive wins on a tie.
            .fold(None::<&Pair>, |best, p| match best {
                Some(b) if b.effect.rank() >= p.effect.rank() => Some(b),
                _ => Some(p),
            });
        match hit {
            Some(p) => Decision {
                effect: p.effect,
                rule: Some(p.id.clone()),
                reason: if p.reason.is_empty() {
                    format!("the delegation rule {} says so", p.id)
                } else {
                    p.reason.clone()
                },
            },
            None => held("no delegation rule names this pair: the owner approves each delegation"),
        }
    }
}

/// The default, and what a crew file that cannot be read says: the owner decides.
pub(crate) fn held(reason: &str) -> Decision {
    Decision {
        effect: Effect::Hold,
        rule: None,
        reason: reason.to_string(),
    }
}

impl Pair {
    fn check(&self) -> Result<(), String> {
        if self.id.is_empty() || self.id.chars().count() > MAX_ID {
            return Err(format!("an id has 1 to {MAX_ID} characters"));
        }
        if !self
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
        {
            return Err("an id is made of letters, digits and . _ : -".into());
        }
        for (field, v) in [("from", &self.from), ("to", &self.to)] {
            if v != ANY && !crate::crew::store::groups::valid_id(v) {
                return Err(format!(
                    "{field} is a crewmate id or \"{ANY}\" (a name can be changed by the crewmate itself), not {v:?}"
                ));
            }
        }
        if self.reason.chars().count() > MAX_TEXT {
            return Err(format!("a reason has at most {MAX_TEXT} characters"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(id: &str, from: &str, to: &str, effect: Effect) -> Pair {
        Pair {
            id: id.into(),
            from: from.into(),
            to: to.into(),
            effect,
            reason: String::new(),
        }
    }

    // The most restrictive rule that names the pair wins, whatever the order of the file; a pair no rule names is held.
    #[test]
    fn the_most_restrictive_matching_rule_wins_and_no_rule_is_a_hold() {
        let d = Delegation {
            rules: vec![
                pair("allow-all-to-b", ANY, "b", Effect::Allow),
                pair("allow-a-b", "a", "b", Effect::Allow),
                pair("deny-a-anyone", "a", ANY, Effect::Deny),
                pair("hold-c-b", "c", "b", Effect::Hold),
                pair("allow-c-b", "c", "b", Effect::Allow),
            ],
            max_per_hour: None,
        };
        let who = |from, to| {
            let x = d.decide(from, to);
            (x.effect, x.rule)
        };
        assert_eq!(who("a", "b"), (Effect::Deny, Some("deny-a-anyone".into())));
        assert_eq!(who("c", "b"), (Effect::Hold, Some("hold-c-b".into())));
        assert_eq!(
            who("d", "b"),
            (Effect::Allow, Some("allow-all-to-b".into()))
        );
        // Pairs are directed: b to a is no pair of a rule.
        assert_eq!(who("b", "a"), (Effect::Hold, None));
        assert_eq!(Delegation::default().decide("a", "b").effect, Effect::Hold);
    }

    #[test]
    fn a_section_that_names_a_crewmate_by_something_that_is_no_id_is_refused() {
        for from in ["Build er", "", "a/b", "ünï"] {
            let d = Delegation {
                rules: vec![pair("r", from, ANY, Effect::Allow)],
                max_per_hour: None,
            };
            assert!(d.check().is_err(), "{from:?}");
        }
        let ok = Delegation {
            rules: vec![pair("r", "k3j9x2", ANY, Effect::Allow)],
            max_per_hour: Some(MAX_PER_HOUR),
        };
        assert_eq!(ok.check(), Ok(()));
        for n in [0, MAX_PER_HOUR + 1] {
            let d = Delegation {
                rules: vec![],
                max_per_hour: Some(n),
            };
            assert!(d.check().is_err(), "{n}");
        }
        let twice = Delegation {
            rules: vec![
                pair("r", ANY, ANY, Effect::Hold),
                pair("r", ANY, ANY, Effect::Deny),
            ],
            max_per_hour: None,
        };
        assert!(twice.check().unwrap_err().contains("used twice"));
    }
}
