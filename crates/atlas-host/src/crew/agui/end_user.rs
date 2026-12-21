//! The person behind a request of an app's token (#1317): `forwardedProps["dev.atlas"].end_user = {id, name}`.
//!
//! A token with `end_users: true` belongs to an app (Koatla) whose people talk to crewmates. The app says who is asking on
//! every request; hostd gives that person a thread, limits and cards of their own, inside the token's. The id is the one the
//! app uses for them, so it is only ever read together with the token: two apps may both have a `u-42`.

use serde_json::Value;

use super::tokens::Token;
use crate::crew::author::{Author, AuthorKind};

/// The longest id and name accepted: an id is whatever key the app has for a person, a name is what a team reads.
const MAX_ID: usize = 128;
const MAX_NAME: usize = 80;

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
            if s.is_empty() || s.chars().count() > max || s.chars().any(char::is_control) {
                return Err(format!(
                    "end_user.{key} is 1 to {max} characters of text, with no control characters"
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            json!({"id": "x".repeat(129), "name": "E"}),
            json!({"id": "u", "name": "x".repeat(81)}),
        ] {
            assert!(
                EndUser::parse(&json!({ "end_user": bad.clone() })).is_err(),
                "{bad}"
            );
        }
    }
}
