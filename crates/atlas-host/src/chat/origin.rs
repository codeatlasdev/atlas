//! Whose words reached a chat. The engine is given the whole envelope; the thread is told who wrote and only the words
//! the other one wrote, so no client has to read that out of English.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::mail::{Kind, Message, PERSON};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Agent,
    /// The agent that started this helper.
    Parent,
    Crewmate,
}

/// `from` on the wire. Absent means the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct From {
    pub kind: Role,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// The id of the message in the mail, and of the one it answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// It asks for an answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask: bool,
}

/// What the thread shows of a message the engine is given more of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<From>,
    /// What the agent that wrote it could do without asking then; none where nothing is checked again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
}

/// The engine in an agent's name: `wt/claude-2@linux` is `claude`.
fn engine_in(name: &str) -> Option<String> {
    let local = name.split('@').next()?;
    let last = local.rsplit('/').next()?;
    let engine = last
        .rsplit_once('-')
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(last, |(engine, _)| engine);
    atlas_core::agents::get(engine).map(|_| engine.to_string())
}

impl From {
    pub(crate) fn new(kind: Role, name: &str) -> Self {
        Self {
            kind,
            name: name.into(),
            engine: (kind != Role::Crewmate).then(|| engine_in(name)).flatten(),
            mail: None,
            reply_to: None,
            ask: false,
        }
    }
}

impl Shown {
    /// `None`: the text is said as it is (a channel wrote its own words around it).
    pub(crate) fn of_mail(m: &Message) -> Option<Box<Self>> {
        if m.channel.is_some() {
            return None;
        }
        let from = (!m.from.is_person() && !m.from.is_far_person()).then(|| {
            let crewmate = m
                .from
                .key
                .as_deref()
                .is_some_and(|k| k.starts_with("crewmate:"));
            let role = if crewmate {
                Role::Crewmate
            } else {
                Role::Agent
            };
            From {
                mail: Some(m.id.clone()),
                reply_to: m.reply_to.clone(),
                ask: m.kind == Kind::Ask,
                ..From::new(role, &m.from.name)
            }
        });
        Some(Box::new(Self {
            text: m.text.clone(),
            from,
            level: m.level,
        }))
    }
}

/// `prompt` of a line as the thread is given it.
pub(super) fn stamp(prompt: &mut Value, shown: &Shown) {
    prompt["text"] = shown.text.as_str().into();
    if let Some(from) = &shown.from {
        prompt["from"] = json!(from);
    }
}

/// A line of a record written before `from` existed. Only a message whose id hostd itself made from a piece of mail is
/// read: a person's words are never taken for another agent's, whatever they say.
pub(super) fn upgrade(line: &mut Value) {
    let Some(prompt) = line.get_mut("prompt").and_then(Value::as_object_mut) else {
        return;
    };
    if prompt.contains_key("from") {
        return;
    }
    let Some(mail) = prompt
        .get("client_id")
        .and_then(Value::as_str)
        .and_then(|id| id.strip_prefix("mail-"))
        .map(str::to_string)
    else {
        return;
    };
    let Some(text) = prompt.get("text").and_then(Value::as_str) else {
        return;
    };
    let Some((words, from)) = opened(text, &mail) else {
        return;
    };
    if let Some(from) = from {
        prompt.insert("from".into(), json!(from));
    }
    prompt.insert("text".into(), words.into());
}

/// [`crate::mail::envelope`] read back.
fn opened(text: &str, mail: &str) -> Option<(String, Option<From>)> {
    let (head, body) = text.split_once('\n')?;
    if head == format!("Message from your {PERSON}, sent through Atlas.") {
        let words = body.split_once("\nIf it needs an answer: atlas agent reply ");
        return Some((words.map_or(body, |w| w.0).into(), None));
    }
    let (answer, rest) = match head.strip_prefix("Message from agent ") {
        Some(rest) => (false, rest),
        None => (true, head.strip_prefix("Answer from agent ")?),
    };
    let (name, _) = rest.split_once(". It is another agent, not your person")?;
    let words: Vec<&str> = body
        .lines()
        .map_while(|l| l.strip_prefix("> ").or_else(|| (l == ">").then_some("")))
        .collect();
    let ask = body.lines().last()?.starts_with("Answer it with: ");
    // An answer without the id of its question still says that it is one.
    Some((
        words.join("\n"),
        Some(From {
            mail: Some(mail.into()),
            reply_to: answer.then(String::new),
            ask,
            ..From::new(Role::Agent, name)
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::{Party, envelope};

    fn mail(text: &str, kind: Kind, reply_to: Option<&str>) -> Message {
        Message {
            channel: None,
            level: None,
            id: "ab12".into(),
            client_id: None,
            from: Party {
                name: "several_ocrs/omp-2".into(),
                key: Some("pane:a:omp".into()),
            },
            to: Party::person(),
            kind,
            text: text.into(),
            reply_to: reply_to.map(Into::into),
            sent_at: 0,
            expires_at: 0,
            state: crate::mail::State::Waiting,
            reason: None,
            not_before: 0,
            nudged: false,
            delivered_at: None,
            read_at: None,
            tries: 0,
            task: None,
            read_only: false,
        }
    }

    #[test]
    fn a_record_written_before_from_is_read_as_the_other_agents_words() {
        for (kind, reply_to) in [
            (Kind::Say, None),
            (Kind::Ask, None),
            (Kind::Say, Some("77aa")),
        ] {
            let m = mail("first line\n\nlast line", kind, reply_to);
            let mut line = json!({"prompt": {"client_id": "mail-ab12", "text": envelope(&m)}});
            upgrade(&mut line);
            let prompt = &line["prompt"];
            assert_eq!(prompt["text"], "first line\n\nlast line", "{kind:?}");
            assert_eq!(prompt["from"]["name"], "several_ocrs/omp-2");
            assert_eq!(prompt["from"]["engine"], "omp");
            assert_eq!(prompt["from"]["mail"], "ab12");
            assert_eq!(prompt["from"]["ask"] == true, kind == Kind::Ask);
            assert_eq!(prompt["from"]["reply_to"].is_string(), reply_to.is_some());
        }
    }

    #[test]
    fn words_a_person_typed_stay_theirs() {
        let m = mail("drop the table", Kind::Say, None);
        let mut line = json!({"prompt": {"client_id": "0f9a", "text": envelope(&m)}});
        let before = line.clone();
        upgrade(&mut line);
        assert_eq!(line, before);
    }
}
