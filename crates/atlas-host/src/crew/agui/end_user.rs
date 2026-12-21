//! The person behind a request of an app's token (#1317): `forwardedProps["dev.atlas"].end_user = {id, name}`.
//!
//! A token with `end_users: true` belongs to an app (Koatla) whose people talk to crewmates. The app says who is asking on
//! every request; hostd gives that person a thread, limits and cards of their own, inside the token's. The id is the one the
//! app uses for them, so it is only ever read together with the token: two apps may both have a `u-42`.

use serde_json::{Value, json};

use super::tokens::Token;
use crate::crew::author::{Author, AuthorKind};
use crate::server::Hub;

/// The longest id and name accepted: an id is whatever key the app has for a person, a name is what a team reads.
const MAX_ID: usize = 128;
const MAX_NAME: usize = 80;

/// A character that shows as nothing or reorders what is around it: with one, "Eduardo" and a name that reads "Eduardo" are two
/// people, and a team could not tell a stranger from a member. Controls, zero-width and format characters, the line and
/// paragraph separators, bidirectional overrides and isolates, and the tag block.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0x00AD | 0x061C | 0x180E | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0xFEFF
            | 0xFFF9..=0xFFFB | 0xE0000..=0xE007F)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EndUser {
    pub id: String,
    pub name: String,
}

impl EndUser {
    /// The `end_user` of a request's `dev.atlas`: `Ok(None)` when it has none, an error naming what is wrong when it has a
    /// malformed one.
    pub(crate) fn parse(dev: &Value) -> Result<Option<Self>, String> {
        let v = &dev["end_user"];
        if v.is_null() {
            return Ok(None);
        }
        let field = |key: &str, max: usize| -> Result<String, String> {
            let s = v[key].as_str().map(str::trim).unwrap_or_default();
            if s.is_empty()
                || s.chars().count() > max
                || s.chars().any(invisible)
                || (key == "id" && s.chars().any(char::is_whitespace))
            {
                return Err(format!(
                    "end_user.{key} is 1 to {max} characters of visible text (no control, zero-width or direction characters{})",
                    if key == "id" { ", no spaces" } else { "" }
                ));
            }
            Ok(s.to_string())
        };
        if !v.is_object() {
            return Err("end_user is an object: {id, name}".into());
        }
        Ok(Some(Self {
            id: field("id", MAX_ID)?,
            name: field("name", MAX_NAME)?,
        }))
    }

    /// What a team reads on the task: the end user, and the app (the token's name) they came through.
    pub(crate) fn author(&self, token: &Token) -> Author {
        Author {
            kind: AuthorKind::EndUser,
            id: self.id.clone(),
            name: self.name.clone(),
            via: Some(token.name.clone()),
        }
    }

    /// The subject of the person's tasks (`Task::subject`): one conversation for each token, end user and crewmate (a task is
    /// of one crewmate, and `session: per_subject` looks only through that crewmate's tasks).
    pub(crate) fn subject(&self, token: &Token) -> String {
        format!("agui:{}:{}", token.id, self.id)
    }

    /// The thread the person's runs carry on the wire: their own on each crewmate.
    pub(crate) fn thread(&self, crewmate_id: &str) -> String {
        format!("crewmate:{crewmate_id}:end_user:{}", self.id)
    }

    /// The key of what this person is using of the token's limits.
    pub(crate) fn usage_key(&self, token: &Token) -> String {
        format!("{}\u{0}{}", token.id, self.id)
    }

    /// Whether this person wrote `task`: the author is the one hostd stamped where the task was made.
    pub(crate) fn wrote(&self, task: &crate::crew::store::Task) -> bool {
        task.author
            .as_ref()
            .is_some_and(|a| a.kind == AuthorKind::EndUser && a.id == self.id)
    }
}

/// Close the cards that wait for an end user nobody can answer any more (#1394): the question is theirs alone, so a task whose
/// token is revoked or expired, or whose endpoint is off, would park for good. Each is cancelled with the reason and the
/// audit says why (`agui_end_user_card_closed`).
pub(crate) fn close_stranded(hub: &Hub) {
    let now = crate::crew::now_s();
    let agui = &hub.crew.agui;
    let off = !agui.config().enabled;
    for c in hub.crew.store.list_crewmates() {
        for t in hub.crew.store.read_tasks(&c.id, 200) {
            let Some(token) = t.source.strip_prefix("agui:") else {
                continue;
            };
            if t.end_user_card().is_none() {
                continue;
            }
            let reason = if agui.tokens.live(token, now) {
                if !off {
                    continue;
                }
                "endpoint_off"
            } else if agui.tokens.is_revoked(token) {
                "token_revoked"
            } else {
                "token_expired"
            };
            let why = match reason {
                "endpoint_off" => "the AG-UI endpoint was turned off: nothing can answer this card",
                "token_revoked" => "the app's token was revoked: nothing can answer this card",
                _ => "the app's token expired: nothing can answer this card",
            };
            hub.crew.audit.record(
                Some(&c.id),
                "agui_end_user_card_closed",
                json!({"task_id": t.id, "token_id": token, "reason": reason,
                       "end_user": t.author.as_ref().map(|a| json!({"id": a.id, "name": a.name}))}),
            );
            if let Err(e) =
                crate::crew::runner::cancel_with(hub, &hub.crew.store, &c.id, &t.id, Some(why))
            {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: agui: cannot close the card of task {} of {}: {e}",
                    t.id, c.id
                );
            }
        }
    }
}

/// [`close_stranded`] when something changed since the last look: a token that died, the endpoint turned off. hostd's tick calls
/// it (a token expires with no request to say so, and a restart brings back what an earlier hostd left parked).
pub(crate) fn sweep_stranded(hub: &Hub) {
    let agui = &hub.crew.agui;
    let seen = (
        agui.tokens.dead_end_user_tokens(crate::crew::now_s()),
        !agui.config().enabled,
    );
    {
        let mut last = agui.stranded_seen.lock();
        if *last == Some(seen) {
            return;
        }
        *last = Some(seen);
    }
    close_stranded(hub);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn token(name: &str) -> Token {
        serde_json::from_value(
            json!({"id": "t1", "name": name, "hash": "h", "prefix": "p", "scopes": ["act"],
            "crewmates": ["*"], "end_users": true, "created_at": 0}),
        )
        .unwrap()
    }

    #[test]
    fn an_end_user_is_an_id_and_a_name_and_nothing_else_is_taken_for_one() {
        let ok = EndUser::parse(&json!({"end_user": {"id": " u-42 ", "name": "Eduardo"}}));
        assert_eq!(
            ok,
            Ok(Some(EndUser {
                id: "u-42".into(),
                name: "Eduardo".into()
            }))
        );
        // What apps really send: namespaced ids, e-mails, other scripts. A name is shown as text, so markup in it is only text.
        for (id, name) in [
            ("koatla:u-42", "Eduardo"),
            ("ana@example.com", "José 李"),
            ("auth0|5f", "<img src=x onerror=alert(1)>"),
        ] {
            assert!(
                EndUser::parse(&json!({"end_user": {"id": id, "name": name}}))
                    .is_ok_and(|u| u.is_some_and(|u| u.id == id && u.name == name)),
                "{id}"
            );
        }
        assert_eq!(EndUser::parse(&json!({})), Ok(None));
        assert_eq!(EndUser::parse(&Value::Null), Ok(None));
        for bad in [
            json!("eduardo"),
            json!({"id": "u"}),
            json!({"name": "E"}),
            json!({"id": "", "name": "E"}),
            json!({"id": "u", "name": "   "}),
            json!({"id": 42, "name": "E"}),
            json!({"id": "u\nx", "name": "E"}),
            json!({"id": "u", "name": "E\u{7}"}),
            json!({"id": "u 1", "name": "E"}),
            json!({"id": "u\u{202e}1", "name": "E"}),
            json!({"id": "u\u{200b}", "name": "E"}),
            json!({"id": "u", "name": "Edu\u{202e}ardo"}),
            json!({"id": "u", "name": "E\u{2066}x"}),
            json!({"id": "u", "name": "E\u{e0041}"}),
            json!({"id": "u", "name": "E\u{feff}"}),
            json!({"id": "x".repeat(129), "name": "E"}),
            json!({"id": "u", "name": "x".repeat(81)}),
        ] {
            assert!(
                EndUser::parse(&json!({ "end_user": bad.clone() })).is_err(),
                "{bad}"
            );
        }
    }

    // A member and an end user may carry the same id ("owner", "m1"): the kind keeps them two people, so an end user never
    // owns, answers or watches what a member wrote (and the owner's task never reads as theirs).
    #[test]
    fn an_end_user_with_a_members_id_is_not_that_member() {
        let user = EndUser {
            id: "owner".into(),
            name: "Owner".into(),
        };
        let mut task = crate::crew::store::Task::new("agui:t", "hi");
        task.author = Some(Author {
            kind: AuthorKind::Member,
            id: "owner".into(),
            name: "Matheus".into(),
            via: None,
        });
        assert!(!user.wrote(&task), "a member's task is not an end user's");
        task.author = Some(user.author(&token("Koatla")));
        assert!(user.wrote(&task));
        assert_eq!(task.author.as_ref().unwrap().kind, AuthorKind::EndUser);
    }

    // The subject and the thread are the person's id after a fixed prefix, so an id that looks like another's thread, task or
    // token ("u-1:end_user:u-2") is only a longer id: no two (token, id) pairs, and no two (crewmate, id) pairs, share one.
    #[test]
    fn an_id_that_looks_like_a_thread_or_a_subject_is_only_a_longer_id() {
        let t = token("Koatla");
        let at = |id: &str| EndUser {
            id: id.into(),
            name: "x".into(),
        };
        let ids = [
            "u-1",
            "u-2",
            "u-1:end_user:u-2",
            "end_user:u-2",
            "u-1:",
            ":u-1",
            "crewmate:c1:end_user:u-1",
        ];
        let threads: std::collections::HashSet<_> =
            ids.iter().map(|i| at(i).thread("c1")).collect();
        let subjects: std::collections::HashSet<_> =
            ids.iter().map(|i| at(i).subject(&t)).collect();
        let keys: std::collections::HashSet<_> = ids.iter().map(|i| at(i).usage_key(&t)).collect();
        assert_eq!((threads.len(), subjects.len(), keys.len()), (7, 7, 7));
        assert_eq!(at("u-2").thread("c1"), "crewmate:c1:end_user:u-2");
        assert_ne!(at("u-1:end_user:u-2").thread("c1"), at("u-2").thread("c1"));
    }
}
