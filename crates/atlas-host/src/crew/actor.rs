//! Who or what decided something, in one shape for every record that names it: the `actor` of an audit line (#683).
//!
//! hostd knows no user directory: the computer has one owner, and every channel that can answer is the owner's
//! (Desktop and the CLI over the socket, a paired phone, the one linked Telegram chat). So a **person** is always
//! `id: "owner"` today, and the channel they used is the `device`: `desktop`, `phone:<node id>`,
//! `telegram:<chat id>`. When hostd learns named users, `id` carries the name and nothing else changes: a crew server with
//! members (`crew::members`, #1254) names the member behind a paired device by their id, and the owner stays `owner`.
//!
//! | `kind`    | `id`                                   | `device`                                          |
//! |-----------|----------------------------------------|---------------------------------------------------|
//! | `person`  | `owner`, or a member's id (`m-1a2b3c4d`) | the channel (`desktop`, `phone:<node>`, `telegram:<chat>`) |
//! | `policy`  | the rule id (`default.destructive`)    | none                                              |
//! | `system`  | what decided: `mode`, `grant`, `rail`, `full_bypass` | the channel of the person who set it, when known  |
//! | `timeout` | `timeout`                              | none                                              |
//! | `agent`   | the crewmate's id (its own action)     | none                                              |
//! | `end_user`| the app's id for the person (`koatla:u-42`), with `name` and `via` (the app) | the token that carried them (`agui:<prefix>`) |

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::server::Hub;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Person,
    Policy,
    System,
    Timeout,
    Agent,
    /// A person outside the crew who answered through an app (#1317): never the owner, never a member.
    EndUser,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub kind: Kind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// How the app names an `end_user`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The app an `end_user` came through (the token's name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

impl Actor {
    /// The owner, on the channel `device` names.
    pub(crate) fn person(device: &str) -> Self {
        Self {
            kind: Kind::Person,
            id: "owner".into(),
            device: Some(device).filter(|d| !d.is_empty()).map(str::to_string),
            name: None,
            via: None,
        }
    }

    /// The end user who answered (`by`, an [`Answered`](crate::crew::routing::Answered) of kind `end_user`), through the
    /// connection `origin` of the app's token.
    pub(crate) fn end_user(by: &crate::crew::routing::Answered, origin: &str) -> Self {
        Self {
            kind: Kind::EndUser,
            id: by.member.clone(),
            device: Some(origin).filter(|d| !d.is_empty()).map(str::to_string),
            name: Some(by.name.clone()),
            via: by.via.clone(),
        }
    }

    /// A policy rule that decided by itself.
    pub(crate) fn rule(id: &str) -> Self {
        Self {
            kind: Kind::Policy,
            id: id.into(),
            device: None,
            name: None,
            via: None,
        }
    }

    /// Nobody answered in time.
    pub(crate) fn timeout() -> Self {
        Self {
            kind: Kind::Timeout,
            id: "timeout".into(),
            device: None,
            name: None,
            via: None,
        }
    }

    /// A crewmate acting on its own (its agent changed its profile, wrote its memory).
    pub(crate) fn agent(crewmate_id: &str) -> Self {
        Self {
            kind: Kind::Agent,
            id: crewmate_id.into(),
            device: None,
            name: None,
            via: None,
        }
    }

    /// hostd's own configuration decided (`mode`, `grant`, `rail`); `device`: who set it, when that is known.
    pub(crate) fn system(what: &str, device: Option<&str>) -> Self {
        Self {
            kind: Kind::System,
            id: what.into(),
            device: device.filter(|d| !d.is_empty()).map(str::to_string),
            name: None,
            via: None,
        }
    }

    /// Who is behind a connection (`Hub::origin_of`: `desktop`, `phone:<node>`, `telegram:<chat>`,
    /// `crewmate:<id>`). The older audit lines named the owner `owner` and nobody `none`: both read.
    pub(crate) fn from_origin(origin: &str) -> Self {
        match origin {
            "owner" => Self::person(""),
            "none" => Self::timeout(),
            o => match o.strip_prefix("crewmate:") {
                Some(id) => Self::agent(id),
                None => Self::person(o),
            },
        }
    }

    /// The decider of an approval: what the answer's `source` says decided it (`person`, `mode`, `grant`, `rail`,
    /// `policy`, `timeout`). `by` is the connection behind it, `rule` the policy rule that decided or held the call.
    pub(crate) fn of_decision(source: &str, by: Option<&str>, rule: Option<&str>) -> Self {
        match (source, rule) {
            ("policy", Some(rule)) => Self::rule(rule),
            ("timeout", _) => Self::timeout(),
            ("mode" | "grant" | "rail" | "inert" | "full_bypass" | "memory", _) => {
                Self::system(source, by)
            }
            // A person, and the sources a person-less path never sets.
            _ => Self::from_origin(by.unwrap_or_default()),
        }
    }

    /// [`from_origin`](Self::from_origin), naming the member when the person is on a device or a Telegram chat that belongs to
    /// one. The device record keeps its member after a revoke, so what a removed member did is still theirs in the audit.
    pub(crate) fn of(hub: &Hub, origin: &str) -> Self {
        Self::from_origin(origin).member(hub, origin)
    }

    /// [`of_decision`](Self::of_decision), naming the member behind `by` when a person decided.
    pub(crate) fn decision(hub: &Hub, source: &str, by: Option<&str>, rule: Option<&str>) -> Self {
        Self::of_decision(source, by, rule).member(hub, by.unwrap_or_default())
    }

    fn member(mut self, hub: &Hub, origin: &str) -> Self {
        if self.kind == Kind::Person
            && let Some(id) = crate::crew::members::member_of(hub, origin)
        {
            self.id = id;
        }
        self
    }

    pub(crate) fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_channel_is_the_owner_on_a_device_and_the_rest_are_not_people() {
        for (origin, device) in [
            ("desktop", "desktop"),
            ("phone:abc123", "phone:abc123"),
            ("telegram:42", "telegram:42"),
        ] {
            assert_eq!(
                Actor::from_origin(origin).to_value(),
                json!({"kind": "person", "id": "owner", "device": device})
            );
        }
        assert_eq!(
            Actor::from_origin("crewmate:c1").to_value(),
            json!({"kind": "agent", "id": "c1"})
        );
        // What the older lines wrote.
        assert_eq!(
            Actor::from_origin("owner").to_value(),
            json!({"kind": "person", "id": "owner"})
        );
        assert_eq!(Actor::from_origin("none"), Actor::timeout());
    }

    #[test]
    fn a_decision_is_attributed_by_what_decided_it() {
        assert_eq!(
            Actor::of_decision("policy", None, Some("no-deploy")).to_value(),
            json!({"kind": "policy", "id": "no-deploy"})
        );
        assert_eq!(
            Actor::of_decision("timeout", None, Some("ignored")),
            Actor::timeout()
        );
        // The mode a person switched: the mode decided, the channel says who set it.
        assert_eq!(
            Actor::of_decision("mode", Some("phone:n1"), None).to_value(),
            json!({"kind": "system", "id": "mode", "device": "phone:n1"})
        );
        // A held call answered by a person, under a rule: the person decided.
        assert_eq!(
            Actor::of_decision("person", Some("desktop"), Some("ask-migrate")).to_value(),
            json!({"kind": "person", "id": "owner", "device": "desktop"})
        );
    }
}
