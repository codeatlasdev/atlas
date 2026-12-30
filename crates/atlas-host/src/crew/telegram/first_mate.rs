//! What the bot does with a message that names no crewmate (#1259): plain text and a photo with no `/task <name>`.
//!
//! - The first mate of the server (`CrewStore::resolve_first_mate`) has it, or the only crewmate there is.
//! - With several crewmates and no first mate the bot queues **nothing**: it answers with one button per crewmate ("Send to
//!   Ana") and keeps the message in memory until a button is tapped (an hour, at most [`MAX_HELD`] at once, never on disk).
//! - After the first pick it offers "Make Ana the first mate" (for a crewmate in no group: the bot speaks for the whole server,
//!   and the first mate of a group is reached with `crew_send {group}`), so the next message needs no pick.
//! - An archived first mate is said once, in the next question.
//! - The reply of every task says who took it ("Ana has it."), so a message that went to the wrong crewmate shows at once.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use atlas_i18n::t_in;
use serde_json::{Value, json};

use super::{TelegramBridge, api_url};
use crate::crew::members::{Ability, check_origin};
use crate::crew::store::Crewmate;
use crate::crew::store::first_mate::FirstMate;

/// How long a message waits for a pick.
const WAIT: Duration = Duration::from_secs(60 * 60);
/// Messages waiting at once; a new one past this drops the oldest.
const MAX_HELD: usize = 20;
/// Buttons in one message: Telegram takes at most 100.
const MAX_BUTTONS: usize = 90;

/// A message that waits for the owner to pick the crewmate it goes to.
pub(super) struct Waiting {
    chat: i64,
    /// The Telegram message as it came (text or photo): a pick delivers it exactly like the first mate would have.
    msg: Value,
    /// The crewmates the buttons name, by id, in the order of the buttons.
    choices: Vec<String>,
    at: Instant,
}

#[derive(Default)]
pub(super) struct Held {
    waiting: HashMap<String, Waiting>,
}

impl Held {
    fn sweep(&mut self) {
        self.waiting.retain(|_, w| w.at.elapsed() < WAIT);
    }

    fn add(&mut self, id: String, w: Waiting) {
        self.sweep();
        if self.waiting.len() >= MAX_HELD
            && let Some(oldest) = self
                .waiting
                .iter()
                .min_by_key(|(_, w)| w.at)
                .map(|(k, _)| k.clone())
        {
            self.waiting.remove(&oldest);
        }
        self.waiting.insert(id, w);
    }
}

impl TelegramBridge {
    /// The crewmate that takes `msg`, which names none. When there is none to take it the chat is told (or asked) and the
    /// message is queued nowhere: `None`.
    pub(super) async fn first_mate_for(&self, chat_id: i64, msg: &Value) -> Option<Crewmate> {
        let hub = self.hub()?;
        // A member's chat makes tasks only if their role does: not asked either.
        if let Err(refusal) = check_origin(&hub, &format!("telegram:{chat_id}"), Ability::Task) {
            self.reply(chat_id, &self.said_of(refusal)).await;
            return None;
        }
        match hub.crew.store.resolve_first_mate(None) {
            FirstMate::Is(c) => Some(*c),
            FirstMate::Nobody => {
                self.reply(chat_id, &t_in!(self.lang(), "crew_telegram_no_crewmates"))
                    .await;
                None
            }
            FirstMate::Ask { choices, archived } => {
                self.ask(chat_id, msg, &choices, archived.as_deref()).await;
                None
            }
        }
    }

    /// Keep `msg` and ask which of `choices` takes it.
    async fn ask(&self, chat_id: i64, msg: &Value, choices: &[Crewmate], archived: Option<&str>) {
        let Ok(id) = atlas_core::sys::random_hex(6) else {
            return;
        };
        let lang = self.lang();
        let all = choices;
        let choices = &choices[..choices.len().min(MAX_BUTTONS)];
        self.held.lock().add(
            id.clone(),
            Waiting {
                chat: chat_id,
                msg: msg.clone(),
                choices: choices.iter().map(|c| c.id.clone()).collect(),
                at: Instant::now(),
            },
        );
        let mut text = match archived {
            Some(name) => t_in!(lang, "crew_telegram_which_crewmate_archived", name = name),
            None => t_in!(lang, "crew_telegram_which_crewmate"),
        };
        // A chat belongs to no group: with every crewmate in one, no mark ever stops the question, so say what does.
        if let Some(hub) = self.hub()
            && all.iter().all(|c| hub.crew.store.group_of(&c.id).is_some())
        {
            text.push_str("\n\n");
            text.push_str(&t_in!(lang, "crew_telegram_which_crewmate_grouped"));
        }
        let rows: Vec<Vec<(String, String)>> = choices
            .iter()
            .enumerate()
            .map(|(n, c)| {
                vec![(
                    t_in!(lang, "crew_telegram_send_to", name = c.name.as_str()),
                    format!("f:{id}:{n}"),
                )]
            })
            .collect();
        self.send_buttons(chat_id, &text, rows).await;
        if archived.is_some()
            && let Some(hub) = self.hub()
        {
            // Said once: the next question is the plain one.
            hub.crew.store.told_first_mate_archived(None);
        }
    }

    /// A message with inline buttons, one `Vec` per row of `rows` (`(label, callback data)`).
    async fn send_buttons(&self, chat_id: i64, text: &str, rows: Vec<Vec<(String, String)>>) {
        let token = self.config.lock().token.clone();
        if token.is_empty() {
            return;
        }
        let keyboard: Vec<Vec<Value>> = rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|(label, data)| json!({"text": label, "callback_data": data}))
                    .collect()
            })
            .collect();
        let body = json!({
            "chat_id": chat_id,
            "text": text,
            "reply_markup": {"inline_keyboard": keyboard},
        });
        if let Some(client) = crate::crew::push::HTTP.as_ref() {
            let _ = client
                .post(api_url(&self.api_base, &token, "sendMessage"))
                .json(&body)
                .send()
                .await;
        }
    }

    /// A tap on "Send to <crewmate>" (`f:<held>:<n>`): the held message goes to that crewmate, and the chat is offered to make
    /// it the first mate.
    pub(super) async fn handle_pick_tap(&self, chat_id: i64, msg_id: i64, id: &str, n: &str) {
        let lang = self.lang();
        // A tap from a chat that is not linked is ignored, like any other message from it.
        if !self.is_linked(chat_id) {
            return;
        }
        let Some(hub) = self.hub() else {
            return;
        };
        let taken = {
            let mut held = self.held.lock();
            held.sweep();
            if held.waiting.get(id).is_some_and(|w| w.chat == chat_id) {
                held.waiting.remove(id)
            } else {
                None
            }
        };
        let crewmate = taken.as_ref().and_then(|w| {
            let at: usize = n.parse().ok()?;
            hub.crew.store.load_crewmate(w.choices.get(at)?).ok()
        });
        let (Some(w), Some(crewmate)) = (taken, crewmate) else {
            self.edit(chat_id, msg_id, &t_in!(lang, "crew_telegram_pick_gone"))
                .await;
            return;
        };
        self.edit(
            chat_id,
            msg_id,
            &t_in!(lang, "crew_telegram_picked", name = crewmate.name.as_str()),
        )
        .await;
        let queued = if w.msg["photo"].is_array() {
            self.deliver_photo(chat_id, &w.msg, &crewmate).await
        } else {
            let (ui, read_only, text) =
                super::strip_marks(w.msg["text"].as_str().unwrap_or("").trim());
            self.create_task_for(
                chat_id,
                &crewmate,
                text,
                &[],
                super::Marks {
                    ui,
                    dictated: false,
                    read_only,
                    command_id: super::telegram_command_id(chat_id, &w.msg),
                },
            )
            .await
        };
        // Offered to whoever may make it (a role below the owner's cannot), while nobody is, and for a crewmate in no group:
        // the bot speaks for the whole server, and the mark of a group is the group's (`crew_send {group}`), so a button that
        // changed nothing here would be a lie.
        if queued
            && hub.crew.store.group_of(&crewmate.id).is_none()
            && check_origin(&hub, &format!("telegram:{chat_id}"), Ability::Crew).is_ok()
            && hub.crew.store.first_mate_of(None).is_none()
        {
            self.send_buttons(
                chat_id,
                &t_in!(
                    lang,
                    "crew_telegram_make_first_mate_offer",
                    name = crewmate.name.as_str()
                ),
                vec![vec![(
                    t_in!(
                        lang,
                        "crew_telegram_make_first_mate",
                        name = crewmate.name.as_str()
                    ),
                    format!("m:{}", crewmate.id),
                )]],
            )
            .await;
        }
    }

    /// A tap on "Make <crewmate> the first mate" (`m:<crewmate>`), through the same command the apps send.
    pub(super) async fn handle_make_first_mate_tap(
        &self,
        chat_id: i64,
        msg_id: i64,
        crewmate_id: &str,
    ) {
        let lang = self.lang();
        if !self.is_linked(chat_id) {
            return;
        }
        let Some(hub) = self.hub() else {
            return;
        };
        let origin = format!("telegram:{chat_id}");
        let made = check_origin(&hub, &origin, Ability::Crew).and_then(|()| {
            crate::crew::handlers::first_mate::set(
                &hub,
                Some(crewmate_id.to_string()),
                None,
                &origin,
            )
        });
        let text = match (made, hub.crew.store.load_crewmate(crewmate_id)) {
            (Ok(_), Ok(c)) => t_in!(
                lang,
                "crew_telegram_first_mate_made",
                name = c.name.as_str()
            ),
            (Err(refusal), _) => self.said_of(refusal),
            (Ok(_), Err(_)) => t_in!(lang, "crew_telegram_pick_gone"),
        };
        self.edit(chat_id, msg_id, &text).await;
    }
}
