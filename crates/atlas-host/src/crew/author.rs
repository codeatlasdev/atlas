//! Who wrote a message, and who answered a card, on a crew shared by several people (#1316).
//!
//! Two records, both written by hostd where the words come in and both absent on a server with no member (nothing about
//! people is recorded there, and a client draws a chat exactly as it did):
//!
//! - **[`Author`]** is on a task (`author`: the person who wrote its prompt). It is the one shape every writer of a message
//!   has: `{"kind": "member" | "end_user", "id", "name", "via"?}`. A `member` is someone on the server (`id` is the member's id,
//!   `owner` for the owner). An `end_user` is a person outside the crew who reached a crewmate through an app (#1317):
//!   `id` is the id the app gave them, `name` how the app names them, `via` the app (`Koatla`); a client says
//!   "Eduardo (via Koatla)". hostd writes `member` only today; #1317 fills in `end_user`.
//! - **[`Answered`](super::routing::Answered)** is who answered a held call, a question or a choice, and from where
//!   (`answered_by`): `{member, name, at, device?}` with `device` one of `desktop`, `phone`, `telegram`, and `kind`/`via`
//!   when the person is an `end_user` (then `member` is their id).
//!
//! The name is the one the person had when they wrote: a member renamed or removed since is still read by id from
//! `member_list` (`former` keeps the name of one removed), so a client prefers that name and falls back to this one.

use serde::{Deserialize, Serialize};

use super::members::OWNER;
use crate::server::Hub;

/// What kind of person wrote a message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorKind {
    /// Someone on this crew server (the owner included).
    #[default]
    Member,
    /// A person outside the crew, through an app (#1317).
    EndUser,
}

impl AuthorKind {
    pub(crate) fn is_member(&self) -> bool {
        *self == Self::Member
    }
}

/// The person behind a message: `{"kind", "id", "name", "via"?}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub kind: AuthorKind,
    pub id: String,
    pub name: String,
    /// The app an `end_user` came through (`Koatla`); never set for a member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

impl Author {
    /// The member behind `origin` (`desktop`, `phone:<node>`, `telegram:<chat>`): the owner when no member's device is.
    pub(crate) fn member(hub: &Hub, origin: &str) -> Self {
        let id = super::members::member_of(hub, origin).unwrap_or_else(|| OWNER.to_string());
        let name = hub
            .crew
            .members
            .get(&id)
            .map_or_else(|| id.clone(), |m| m.name);
        Self {
            kind: AuthorKind::Member,
            id,
            name,
            via: None,
        }
    }
}

/// Where a person answered from: `desktop` (Atlas Desktop on this computer or paired over iroh), `phone`, `telegram`; `None` for
/// a channel that is not a person's.
pub(crate) fn device_of(hub: &Hub, origin: &str) -> Option<&'static str> {
    if let Some(node) = origin.strip_prefix("phone:") {
        return Some(match hub.mobile.kind_of(node).as_deref() {
            Some("desktop") => "desktop",
            _ => "phone",
        });
    }
    match origin {
        "desktop" => Some("desktop"),
        o if o.starts_with("telegram:") => Some("telegram"),
        _ => None,
    }
}
