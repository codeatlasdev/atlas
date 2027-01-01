//! Telegram polling bridge.
//!
//! Config at `<dir>/telegram.json` (0600): `{token, chats: [i64]}`: the token and the owner's chats. The chats of a member
//! of the crew (`crew::members`, #1315) are in `<dir>/members/telegram.json`, never in the file an older hostd rewrites:
//! it would read them as the owner's.
//! A test's daemon talks to its fake Bot API (`talk_to`).
//!
//! Poll loop: `getUpdates?timeout=50&offset=<offset>`, backoff 5 s → 5 min on error.
//! Outbound messages use the same reqwest client as `push.rs`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use atlas_i18n::t_in;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::crew::delivery::{Delivery, DeliveryState, RETRIES, backoff, reason};
use crate::crew::store::receipts::Done;
use crate::paths::Loaded;
use crate::server::Hub;

mod first_mate;
mod voice_notes;

// ─── config ──────────────────────────────────────────────────────────────────

#[derive(Clone, Serialize, Deserialize, Default)]
struct TelegramConfig {
    token: String,
    #[serde(default)]
    chats: Vec<i64>,
}

fn config_path(dir: &Path) -> PathBuf {
    dir.join("telegram.json")
}

/// The chats that belong to a member (`members/telegram.json`): a chat is the owner's or one member's, never both.
#[derive(Clone, Serialize, Deserialize, Default)]
struct MemberChats {
    #[serde(default)]
    chats: Vec<MemberChat>,
}

#[derive(Clone, Serialize, Deserialize)]
struct MemberChat {
    chat_id: i64,
    member: String,
}

fn member_chats_path(dir: &Path) -> PathBuf {
    dir.join("members").join("telegram.json")
}

/// Why Telegram did not take a call: the reason code of `crew::delivery`, never the request (its URL holds the token).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SendError {
    pub reason: &'static str,
    pub status: Option<u16>,
    /// The seconds a 429 asks to wait.
    pub retry_after: Option<u64>,
}

/// The longest wait a 429 is honoured for; past it the message is recorded as failed.
const RETRY_AFTER_MAX: u64 = 300;

/// Make one Bot API call and read what Telegram answered. A 429 that names `retry_after` is waited out, a network or
/// server error is waited a moment (a lost connection may then deliver the message twice, which beats not at all), and
/// the call is made again, [`RETRIES`] times in all. The error is the last one.
async fn call(request: impl Fn() -> reqwest::RequestBuilder) -> Result<Value, SendError> {
    let mut retries = 0;
    loop {
        let failed = |reason, status| SendError {
            reason,
            status,
            retry_after: None,
        };
        let response = match request().send().await {
            Ok(r) => r,
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: telegram: {}", e.without_url());
                if retries < RETRIES {
                    retries += 1;
                    backoff(retries).await;
                    continue;
                }
                return Err(failed(reason::NETWORK, None));
            }
        };
        let status = response.status().as_u16();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(body);
        }
        let retry_after = body["parameters"]["retry_after"].as_u64();
        if status == 429
            && let Some(wait) = retry_after.filter(|w| *w <= RETRY_AFTER_MAX)
            && retries < RETRIES
        {
            retries += 1;
            tokio::time::sleep(Duration::from_secs(wait)).await;
            continue;
        }
        if status >= 500 && retries < RETRIES {
            retries += 1;
            backoff(retries).await;
            continue;
        }
        // i18n-ignore: log
        eprintln!("atlas crew: telegram answered {status}");
        return Err(SendError {
            retry_after,
            ..failed(
                match status {
                    403 => reason::BLOCKED,
                    429 => reason::RATE_LIMITED,
                    500.. => reason::SERVER,
                    _ => reason::REJECTED,
                },
                Some(status),
            )
        });
    }
}

/// The task (or tasks a counted message stands for) and the person a send is recorded on.
#[derive(Clone)]
pub(crate) struct Track {
    pub crewmate_id: String,
    pub tasks: Vec<String>,
    pub who: String,
    pub count: u32,
}

impl Track {
    fn record(&self, hub: Option<&Hub>, failed: Option<SendError>) {
        let Some(hub) = hub else { return };
        let state = match failed {
            Some(_) => DeliveryState::Failed,
            None => DeliveryState::Sent,
        };
        let mut d = Delivery::new(&self.who, "telegram", state, failed.map(|f| f.reason));
        d.count = (self.count > 1).then_some(self.count);
        if let Some(f) = failed {
            d.status = f.status;
            d.until = f.retry_after.map(|s| d.at + s);
        }
        crate::crew::delivery::record(hub, &self.crewmate_id, &self.tasks, &d);
    }
}

/// One `sendMessage` of a report: a message that waits for an answer is remembered, so the offer can edit it when
/// someone else answers. The first failure of the chats is kept in `failed`.
async fn send(
    client: &reqwest::Client,
    url: String,
    body: &Value,
    (hub, offer, chat_id): (Option<&Hub>, Option<&str>, i64),
    failed: &mut Option<SendError>,
) {
    match call(|| client.post(&url).json(body)).await {
        Ok(v) => {
            if let (Some(hub), Some(offer), Some(message_id)) =
                (hub, offer, v["result"]["message_id"].as_i64())
            {
                crate::crew::routing::note_message(hub, offer, chat_id, message_id);
            }
        }
        Err(e) => {
            failed.get_or_insert(e);
        }
    }
}

/// Where a message goes: the chats, and for one that waits for an answer the offer it belongs to (`crew::routing`), so
/// the chats that did not answer can be told who did.
#[derive(Clone, Copy)]
pub(crate) struct To<'a> {
    pub chats: &'a [i64],
    pub offer: Option<&'a str>,
    /// Where the result of the send is recorded; `None` for a message about no task.
    pub track: Option<&'a Track>,
}

impl<'a> To<'a> {
    /// A message about no task: nothing records its delivery.
    pub(crate) fn chats(chats: &'a [i64]) -> Self {
        Self {
            chats,
            offer: None,
            track: None,
        }
    }
}

/// Telegram Bot API endpoint for `method`. `/bot<token>/` is Telegram's own path ("bot" is their
/// product name, not our vocabulary: never rename it; `messages_go_to_telegrams_bot_api_path`).
fn api_url(base: &str, token: &str, method: &str) -> String {
    format!("{base}/bot{token}/{method}")
}

/// Where Telegram serves the files `getFile` names: the same `/bot<token>/` segment, behind `/file`.
fn file_url(base: &str, token: &str, file_path: &str) -> String {
    format!("{base}/file/bot{token}/{file_path}")
}

/// The most photos Telegram takes in one `sendMediaGroup`.
pub(crate) const MEDIA_GROUP_MAX: usize = 10;

/// A leading `/ui` marks the message as a UI task: `(true, rest)` (`rest` is empty for a bare `/ui`); anything
/// else is `(false, text)`. The rest is read as always (`/task <name> <text>`, a plain prompt), so
/// `/ui /task Ana fix the header` works. `/uikit` is not `/ui`.
fn strip_ui(text: &str) -> (bool, &str) {
    if text == "/ui" {
        return (true, "");
    }
    match text.strip_prefix("/ui ") {
        Some(rest) => (true, rest.trim()),
        None => (false, text),
    }
}

/// A leading `/readonly` marks the message as a task that only looks (`Task.read_only`, #1243): `(true, rest)`; anything else is
/// `(false, text)`. Read the way `/ui` is, so `/readonly /task Ana which PRs are stuck` works. `/readonlyx` is not `/readonly`.
fn strip_read_only(text: &str) -> (bool, &str) {
    if text == "/readonly" {
        return (true, "");
    }
    match text.strip_prefix("/readonly ") {
        Some(rest) => (true, rest.trim()),
        None => (false, text),
    }
}

/// The agent's images of a task, `(name, bytes)`, up to [`MEDIA_GROUP_MAX`] of them: the newest, the ones
/// the agent took last being the "after". An image whose file cannot be read is left out and logged.
fn card_images_of(
    store: &crate::crew::store::CrewStore,
    crewmate_id: &str,
    task_id: &str,
) -> Vec<(String, Vec<u8>)> {
    let Some(task) = store.task(crewmate_id, task_id) else {
        return vec![];
    };
    let agent: Vec<_> = task
        .attachments
        .iter()
        .filter(|a| a.source == crate::crew::attachments::SOURCE_AGENT)
        .collect();
    let skip = agent.len().saturating_sub(MEDIA_GROUP_MAX);
    agent[skip..]
        .iter()
        .filter_map(
            |a| match crate::crew::attachments::read(store, crewmate_id, &task, &a.name) {
                Ok((a, bytes)) => Some((a.name, bytes)),
                Err(e) => {
                    // i18n-ignore: log
                    eprintln!(
                        "atlas telegram: image {} of task {task_id} not sent: {e}",
                        a.name
                    );
                    None
                }
            },
        )
        .collect()
}

/// The `callback_data` of an Allow (`allow`) or Deny tap: `a:<req>:<1|0>[:<action hash>]`. Telegram allows 64 bytes.
fn approval_data(req: &str, allow: bool, action_hash: &str) -> String {
    let base = format!("a:{req}:{}", u8::from(allow));
    if action_hash.is_empty() {
        base
    } else {
        format!("{base}:{action_hash}")
    }
}

/// The `multipart/form-data` body of a `sendMediaGroup` for `chat_id`: a `media` JSON array whose items
/// point (`attach://f<i>`) at the file parts, then one part per image. Built by hand, so no `multipart`
/// feature of reqwest is needed for it. Returns the `content-type` (with the boundary) and the body.
pub(crate) fn media_group_body(chat_id: i64, images: &[(String, Vec<u8>)]) -> (String, Vec<u8>) {
    let boundary = format!("atlas-{}", crate::paths::new_id());
    let media: Vec<Value> = images
        .iter()
        .enumerate()
        .map(|(i, _)| json!({"type": "photo", "media": format!("attach://f{i}")}))
        .collect();
    let mut body = Vec::new();
    let text_part = |body: &mut Vec<u8>, name: &str, value: &str| {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    };
    text_part(&mut body, "chat_id", &chat_id.to_string());
    text_part(&mut body, "media", &Value::Array(media).to_string());
    for (i, (name, bytes)) in images.iter().enumerate() {
        // The name is ours (`attachments::safe_name`: `[A-Za-z0-9._-]`), so it needs no escaping here.
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"f{i}\"; filename=\"{name}\"\r\n\
                 Content-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

// ─── link code ───────────────────────────────────────────────────────────────

struct LinkCode {
    code: String,
    /// The member the chat becomes a channel of; `None`: the owner's.
    member: Option<String>,
    expires: Instant,
    /// Wrong `/start` codes since this code was issued, from any chat.
    wrong: u8,
}

/// Wrong codes a link code survives. The fifth kills it: six digits are guessable by brute force
/// within the ten minutes it lives, and a linked chat can queue tasks and answer every approval.
const MAX_WRONG_CODES: u8 = 5;

enum LinkAttempt {
    Linked(Option<String>),
    Wrong,
}

// ─── language ────────────────────────────────────────────────────────────────

/// The hostd directories whose bridge speaks a fixed language (tests): a daemon the test cannot reach into
/// builds its own bridge, so the language is registered by the directory it serves.
#[cfg(all(test, unix))]
static SPEAKING: Mutex<Vec<(PathBuf, &'static str)>> = Mutex::new(Vec::new());

/// The bridge serving `dir` speaks `tag` whatever the machine is set to (tests).
#[cfg(all(test, unix))]
pub(crate) fn speak_in(dir: &Path, tag: &'static str) {
    SPEAKING.lock().push((dir.to_path_buf(), tag));
}

/// The hostd directories whose bridge talks to a test's fake Bot API, by directory as [`SPEAKING`] is. Not an
/// environment variable: that is the whole process's, so a daemon of one test could read the fake of another, or none
/// and send to the real API.
#[cfg(all(test, unix))]
static TALKING: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

/// The bridge serving `dir` talks to the Bot API at `base` (tests).
#[cfg(all(test, unix))]
pub(crate) fn talk_to(dir: &Path, base: &str) {
    TALKING.lock().push((dir.to_path_buf(), base.to_string()));
}

#[cfg(all(test, unix))]
fn fixed_api(dir: &Path) -> Option<String> {
    TALKING
        .lock()
        .iter()
        .rev()
        .find(|(d, _)| d == dir)
        .map(|(_, base)| base.clone())
}

#[cfg(all(test, unix))]
fn fixed_lang(dir: &Path) -> Option<&'static str> {
    SPEAKING
        .lock()
        .iter()
        .rev()
        .find(|(d, _)| d == dir)
        .map(|(_, t)| *t)
}

#[cfg(not(all(test, unix)))]
fn fixed_lang(_dir: &Path) -> Option<&'static str> {
    None
}

// ─── bridge ──────────────────────────────────────────────────────────────────

pub(crate) struct TelegramBridge {
    dir: PathBuf,
    /// Where an unreadable `telegram.json` was kept at start, if there was one.
    corrupt_aside: Option<PathBuf>,
    api_base: String,
    hub_weak: OnceLock<Weak<Hub>>,
    config: Mutex<TelegramConfig>,
    member_chats: Mutex<Vec<MemberChat>>,
    link: Mutex<Option<LinkCode>>,
    /// A language fixed for this bridge (tests); `None` follows the machine, see [`TelegramBridge::lang`].
    lang: Option<&'static str>,
    /// Voice notes echoed and waiting for Send, Edit or Cancel (`voice_notes`).
    voice: Mutex<voice_notes::VoiceState>,
    /// Messages that named no crewmate and wait for the owner to pick one (`first_mate`).
    held: Mutex<first_mate::Held>,
}

impl TelegramBridge {
    pub(crate) fn new(dir: PathBuf) -> Self {
        #[cfg(all(test, unix))]
        if let Some(api) = fixed_api(&dir) {
            return Self::new_with_api(dir, api);
        }
        Self::new_with_api(dir, "https://api.telegram.org")
    }

    pub(crate) fn new_with_api(dir: PathBuf, api_base: impl Into<String>) -> Self {
        // A telegram.json that cannot be parsed is set aside (never overwritten by the next `set_token`) and
        // named in `status`, so the client can say why Telegram went quiet.
        let (config, corrupt_aside) = match crate::paths::read_json_or_aside(&config_path(&dir)) {
            Ok(Loaded::Ok(c)) => (c, None),
            Ok(Loaded::Missing) => (TelegramConfig::default(), None),
            Ok(Loaded::Corrupt(aside)) => (TelegramConfig::default(), Some(aside)),
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: cannot read telegram.json: {e}");
                (TelegramConfig::default(), None)
            }
        };
        let member_chats = match crate::paths::read_json_or_aside(&member_chats_path(&dir)) {
            Ok(Loaded::Ok(MemberChats { chats })) => chats,
            Ok(Loaded::Missing | Loaded::Corrupt(_)) => vec![],
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: cannot read members/telegram.json: {e}");
                vec![]
            }
        };
        let lang = fixed_lang(&dir);
        Self {
            corrupt_aside,
            dir,
            api_base: api_base.into(),
            hub_weak: OnceLock::new(),
            config: Mutex::new(config),
            member_chats: Mutex::new(member_chats),
            link: Mutex::new(None),
            lang,
            voice: Mutex::new(Default::default()),
            held: Mutex::new(Default::default()),
        }
    }

    /// Set the Hub back-reference (called once from `CrewHub::start`).
    fn handed_over(&self) -> bool {
        self.hub().is_some_and(|h| h.crew.handoff.is_over())
    }

    pub(crate) fn set_hub(&self, hub: Weak<Hub>) {
        let _ = self.hub_weak.set(hub);
    }

    /// The language of the machine running hostd, read at every message: hostd lives for days, and
    /// Settings → Language writes `~/.atlas/language`, which `atlas_i18n::t!` (its language is read once
    /// per process) would not follow until a restart. The texts go to the crew owner, who is whoever
    /// owns this machine, never to the language of the chat or of the engine's reply.
    pub(crate) fn lang(&self) -> &'static str {
        self.lang.unwrap_or_else(atlas_core::lang::resolve)
    }

    /// This bridge speaks `tag` whatever the machine is set to.
    #[cfg(test)]
    pub(crate) fn with_lang(mut self, tag: &'static str) -> Self {
        self.lang = Some(tag);
        self
    }

    fn hub(&self) -> Option<Arc<Hub>> {
        self.hub_weak.get()?.upgrade()
    }

    /// Set or clear the Telegram bot token (from @BotFather), saving to disk.
    pub(crate) fn set_token(&self, token: Option<String>) -> io::Result<()> {
        let mut cfg = self.config.lock();
        cfg.token = token.unwrap_or_default();
        self.save_config(&cfg)
    }

    /// Currently active 6-digit link code, if any (not expired). Used in tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn link_code(&self) -> Option<String> {
        let g = self.link.lock();
        g.as_ref()
            .filter(|lc| lc.expires > Instant::now())
            .map(|lc| lc.code.clone())
    }

    /// Generate a new 6-digit link code valid for 10 min and return it. The chat that sends it becomes a channel of
    /// `member` (the owner's when `None`).
    pub(crate) fn start_link(&self, member: Option<&str>) -> String {
        let code = match atlas_core::sys::random_hex(3) {
            Ok(h) => {
                // 3 hex bytes = 6 hex chars; use decimal for friendliness
                let n = u32::from_str_radix(&h, 16).unwrap_or(0) % 1_000_000;
                format!("{n:06}")
            }
            Err(_) => "000000".to_string(),
        };
        *self.link.lock() = Some(LinkCode {
            code: code.clone(),
            member: member.map(str::to_string),
            expires: Instant::now() + Duration::from_secs(600),
            wrong: 0,
        });
        code
    }

    /// `{configured, chats}` for `crew_telegram_status`: whether a token is set and how many chats
    /// are linked. The token is never part of it. Once a member has a chat, `by_member` says how many each one has
    /// (the owner is `owner`).
    pub(crate) fn status(&self) -> Value {
        let cfg = self.config.lock();
        let members = self.member_chats.lock();
        let mut status = json!({
            "configured": !cfg.token.is_empty(),
            "chats": cfg.chats.len() + members.len(),
        });
        if !members.is_empty() {
            let mut by: std::collections::BTreeMap<&str, usize> =
                [(crate::crew::members::OWNER, cfg.chats.len())].into();
            for c in members.iter() {
                *by.entry(c.member.as_str()).or_default() += 1;
            }
            status["by_member"] = json!(by);
        }
        if let Some(aside) = &self.corrupt_aside {
            status["corrupt_aside"] = json!(aside.display().to_string());
        }
        status
    }

    /// Whether `chat_id` is a linked chat: the owner's or a member's.
    pub(crate) fn is_linked(&self, chat_id: i64) -> bool {
        self.config.lock().chats.contains(&chat_id)
            || self
                .member_chats
                .lock()
                .iter()
                .any(|c| c.chat_id == chat_id)
    }

    /// True if at least one chat is linked.
    pub(crate) fn has_linked_chat(&self) -> bool {
        !self.config.lock().chats.is_empty() || !self.member_chats.lock().is_empty()
    }

    /// The member a chat belongs to: `None` for the owner's chats and for a chat that is not linked.
    pub(crate) fn member_of(&self, chat_id: i64) -> Option<String> {
        self.member_chats
            .lock()
            .iter()
            .find(|c| c.chat_id == chat_id)
            .map(|c| c.member.clone())
    }

    /// The chats of `who`: a member's id, or `owner` for the ones linked before there were members.
    pub(crate) fn chats_of(&self, who: &str) -> Vec<i64> {
        if who == crate::crew::members::OWNER {
            return self.config.lock().chats.clone();
        }
        self.member_chats
            .lock()
            .iter()
            .filter(|c| c.member == who)
            .map(|c| c.chat_id)
            .collect()
    }

    /// Whether a bot is set: without one there is no Telegram channel to report on.
    pub(crate) fn configured(&self) -> bool {
        !self.config.lock().token.is_empty()
    }

    /// Nothing to send to: said on the task rather than nowhere.
    fn not_linked(&self, track: Option<&Track>) {
        let (Some(t), Some(hub)) = (track, self.hub()) else {
            return;
        };
        if !self.configured() {
            return;
        }
        let d = Delivery::new(
            &t.who,
            "telegram",
            DeliveryState::Skipped,
            Some(reason::NO_CHAT),
        );
        crate::crew::delivery::record(&hub, &t.crewmate_id, &t.tasks, &d);
    }

    /// Fire-and-forget: send `text` to `to`.
    pub(crate) fn send_message(&self, to: To<'_>, text: &str) {
        let token = self.config.lock().token.clone();
        if token.is_empty() || to.chats.is_empty() {
            self.not_linked(to.track);
            return;
        }
        let chats = to.chats.to_vec();
        let offer = to.offer.map(str::to_string);
        let hub = self.hub();
        let track = to.track.cloned();
        let text = text.to_string();
        let base = self.api_base.clone();
        tokio::spawn(async move {
            let Some(client) = crate::crew::push::HTTP.as_ref() else {
                return;
            };
            let mut failed = None;
            for chat_id in chats {
                let url = api_url(&base, &token, "sendMessage");
                let body = json!({"chat_id": chat_id, "text": text});
                let at = (hub.as_deref(), offer.as_deref(), chat_id);
                send(client, url, &body, at, &mut failed).await;
            }
            if let Some(t) = track {
                t.record(hub.as_deref(), failed);
            }
        });
    }

    /// Fire-and-forget: replace the text of a message this bridge sent (its buttons go with it).
    pub(crate) fn edit_message(&self, chat_id: i64, message_id: i64, text: String) {
        let token = self.config.lock().token.clone();
        if token.is_empty() {
            return;
        }
        let base = self.api_base.clone();
        tokio::spawn(async move {
            let Some(client) = crate::crew::push::HTTP.as_ref() else {
                return;
            };
            let url = api_url(&base, &token, "editMessageText");
            let body = json!({"chat_id": chat_id, "message_id": message_id, "text": text});
            let _ = call(|| client.post(&url).json(&body)).await;
        });
    }

    /// Send an approval request with Allow / Deny inline keyboard to `to`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn send_approval(
        &self,
        to: To<'_>,
        crewmate_name: &str,
        tool_name: &str,
        tool_input: &serde_json::Value,
        omitted: Option<(u64, &str)>,
        req: &str,
        action_hash: &str,
    ) {
        let token = self.config.lock().token.clone();
        if token.is_empty() || to.chats.is_empty() {
            self.not_linked(to.track);
            return;
        }
        let chats = to.chats.to_vec();
        let offer = to.offer.map(str::to_string);
        let hub = self.hub();
        let track = to.track.cloned();
        let lang = self.lang();
        let text = t_in!(
            lang,
            "crew_telegram_approval_prompt",
            name = crewmate_name,
            tool = tool_name,
            // An input too large for the event is not here to read: the message says where to read it and offers only Deny.
            input = match omitted {
                Some((bytes, sha)) => t_in!(
                    lang,
                    "crew_telegram_input_too_large",
                    bytes = bytes,
                    digest = sha.chars().take(12).collect::<String>()
                ),
                None => serde_json::to_string_pretty(tool_input).unwrap_or_default(),
            }
        );
        // The tap carries the hash of the call the message shows (`agent_approve {action_hash}`): an answer for a call
        // that has changed since is refused. 2 + 12 + 3 + 32 bytes, inside Telegram's 64.
        let (req, hash) = (req.to_string(), action_hash.to_string());
        let (allow, deny) = (
            t_in!(lang, "crew_telegram_button_allow"),
            t_in!(lang, "crew_telegram_button_deny"),
        );
        let base = self.api_base.clone();
        let omitted = omitted.is_some();
        tokio::spawn(async move {
            let Some(client) = crate::crew::push::HTTP.as_ref() else {
                return;
            };
            let deny_button =
                json!({"text": deny, "callback_data": approval_data(&req, false, &hash)});
            let keyboard = if omitted {
                json!({"inline_keyboard": [[deny_button]]})
            } else {
                json!({"inline_keyboard": [[
                    {"text": allow, "callback_data": approval_data(&req, true, &hash)},
                    deny_button
                ]]})
            };
            let mut failed = None;
            for chat_id in &chats {
                let url = api_url(&base, &token, "sendMessage");
                let body = json!({
                    "chat_id": chat_id,
                    "text": text,
                    "parse_mode": "Markdown",
                    "reply_markup": keyboard
                });
                let at = (hub.as_deref(), offer.as_deref(), *chat_id);
                send(client, url, &body, at, &mut failed).await;
            }
            if let Some(t) = track {
                t.record(hub.as_deref(), failed);
            }
        });
    }

    /// Tell every linked chat that a task waits on a card (`Refused` by the guards, `ProveUi` without
    /// captures, `UnattendedEngine` on an engine that cannot ask): the agent's images of the task first, as one media
    /// group (at most [`MEDIA_GROUP_MAX`]), then `body` with its `buttons` (`r:<task>:<o|r|u>`, answered in
    /// `handle_callback` like the card on the apps). Sent in this order from one task, so the buttons never arrive
    /// before the pictures they are about.
    pub(crate) fn send_card(
        &self,
        to: To<'_>,
        crewmate_name: &str,
        crewmate_id: &str,
        task_id: &str,
        body: CardBody<'_>,
        buttons: CardButtons,
    ) {
        let token = self.config.lock().token.clone();
        if token.is_empty() || to.chats.is_empty() {
            self.not_linked(to.track);
            return;
        }
        let chats = to.chats.to_vec();
        let offer = to.offer.map(str::to_string);
        let hub = self.hub();
        let track = to.track.cloned();
        let images = self
            .hub()
            .map(|hub| card_images_of(&hub.crew.store, crewmate_id, task_id));
        let lang = self.lang();
        let text = match body {
            CardBody::Reasons(reasons) => t_in!(
                lang,
                "crew_telegram_card_needs_you",
                name = crewmate_name,
                reasons = reasons
                    .iter()
                    .map(|r| format!("- {r}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            CardBody::Text(text) => text.to_string(),
            CardBody::Unattended { engine } => t_in!(
                lang,
                "crew_telegram_card_unattended",
                name = crewmate_name,
                engine = engine,
                command = r#"crew_policy_set {"scope": "crew", "allow_unattended_engines": true}"#
            ),
        }
        .chars()
        .take(4000)
        .collect::<String>();
        let keyboard = json!({"inline_keyboard": [match buttons {
            CardButtons::OverrideRetry => vec![
                json!({"text": t_in!(lang, "crew_telegram_button_override"), "callback_data": format!("r:{task_id}:o")}),
                json!({"text": t_in!(lang, "crew_telegram_button_retry"), "callback_data": format!("r:{task_id}:r")}),
            ],
            CardButtons::RetryOnly => vec![
                json!({"text": t_in!(lang, "common_action_retry"), "callback_data": format!("r:{task_id}:u")}),
            ],
            CardButtons::BudgetTask => vec![
                json!({"text": t_in!(lang, "crew_telegram_button_budget_raise"), "callback_data": format!("b:{task_id}:r")}),
                json!({"text": t_in!(lang, "crew_telegram_button_budget_stop"), "callback_data": format!("b:{task_id}:s")}),
            ],
            CardButtons::Delegation => vec![
                json!({"text": t_in!(lang, "crew_telegram_button_allow"), "callback_data": format!("d:{task_id}:a")}),
                json!({"text": t_in!(lang, "crew_telegram_button_deny"), "callback_data": format!("d:{task_id}:n")}),
            ],
            CardButtons::BudgetCrewmate => vec![
                json!({"text": t_in!(lang, "crew_telegram_button_budget_raise"), "callback_data": format!("c:{crewmate_id}:r")}),
            ],
        }]});
        let base = self.api_base.clone();
        tokio::spawn(async move {
            let Some(client) = crate::crew::push::HTTP.as_ref() else {
                return;
            };
            let mut failed = None;
            for chat_id in chats {
                if let Some(images) = images.as_ref().filter(|i| !i.is_empty()) {
                    let (content_type, body) = media_group_body(chat_id, images);
                    let url = api_url(&base, &token, "sendMediaGroup");
                    // The pictures are extra: the message below is what the delivery records.
                    let _ = call(|| {
                        client
                            .post(&url)
                            .header("content-type", &content_type)
                            .body(body.clone())
                    })
                    .await;
                }
                let url = api_url(&base, &token, "sendMessage");
                let body = json!({"chat_id": chat_id, "text": text, "reply_markup": keyboard});
                let at = (hub.as_deref(), offer.as_deref(), chat_id);
                send(client, url, &body, at, &mut failed).await;
            }
            if let Some(t) = track {
                t.record(hub.as_deref(), failed);
            }
        });
    }

    /// Spawn the poll loop.
    pub(crate) fn start(self: Arc<Self>) {
        tokio::spawn(async move { self.poll_loop().await });
    }

    // ── config helpers ─────────────────────────────────────────────────────

    fn save_config(&self, cfg: &TelegramConfig) -> io::Result<()> {
        let data =
            serde_json::to_vec(cfg).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        crate::paths::write_private(&config_path(&self.dir), &data)
    }

    /// Link `chat_id` as the owner's: a chat a member had becomes the owner's.
    fn add_chat(&self, chat_id: i64) -> io::Result<()> {
        self.drop_member_chat(chat_id)?;
        let mut cfg = self.config.lock();
        if !cfg.chats.contains(&chat_id) {
            cfg.chats.push(chat_id);
            self.save_config(&cfg)?;
        }
        Ok(())
    }

    /// Link `chat_id` as a channel of `member`: a chat the owner had becomes theirs, and a chat has one person.
    fn add_member_chat(&self, chat_id: i64, member: &str) -> io::Result<()> {
        {
            let mut cfg = self.config.lock();
            if cfg.chats.contains(&chat_id) {
                cfg.chats.retain(|c| *c != chat_id);
                self.save_config(&cfg)?;
            }
        }
        let mut chats = self.member_chats.lock();
        let mut next = chats.clone();
        next.retain(|c| c.chat_id != chat_id);
        next.push(MemberChat {
            chat_id,
            member: member.to_string(),
        });
        self.save_member_chats(&next)?;
        *chats = next;
        Ok(())
    }

    fn drop_member_chat(&self, chat_id: i64) -> io::Result<()> {
        let mut chats = self.member_chats.lock();
        if chats.iter().any(|c| c.chat_id == chat_id) {
            let next: Vec<_> = chats
                .iter()
                .filter(|c| c.chat_id != chat_id)
                .cloned()
                .collect();
            self.save_member_chats(&next)?;
            *chats = next;
        }
        Ok(())
    }

    fn save_member_chats(&self, chats: &[MemberChat]) -> io::Result<()> {
        let path = member_chats_path(&self.dir);
        if let Some(dir) = path.parent() {
            // tree-access: hostd's own members directory under its state dir, never a crewmate's tree
            std::fs::create_dir_all(dir)?;
        }
        let data = serde_json::to_vec(&MemberChats {
            chats: chats.to_vec(),
        })
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        crate::paths::write_private(&path, &data)
    }

    /// Unlink every chat of `member` (they were removed from the crew): how many there were.
    pub(crate) fn unlink_member(&self, member: &str) -> io::Result<usize> {
        let mut chats = self.member_chats.lock();
        let next: Vec<_> = chats
            .iter()
            .filter(|c| c.member != member)
            .cloned()
            .collect();
        let gone = chats.len() - next.len();
        if gone > 0 {
            self.save_member_chats(&next)?;
            *chats = next;
        }
        Ok(gone)
    }

    // ── poll loop ──────────────────────────────────────────────────────────

    async fn poll_loop(&self) {
        let mut offset: i64 = 0;
        let mut backoff = Duration::from_secs(5);
        const MAX_BACKOFF: Duration = Duration::from_secs(300);

        loop {
            let token = self.config.lock().token.clone();
            if token.is_empty() {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
            let base = self.api_base.clone();
            let url = format!(
                "{}?timeout=50&offset={offset}&allowed_updates=message,callback_query",
                api_url(&base, &token, "getUpdates")
            );
            let Some(client) = crate::crew::push::HTTP.as_ref() else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let res = tokio::time::timeout(Duration::from_secs(65), client.get(&url).send()).await;

            match res {
                Ok(Ok(resp)) => {
                    backoff = Duration::from_secs(5);
                    match resp.json::<Value>().await {
                        Ok(v) if v["ok"] == true => {
                            if let Some(updates) = v["result"].as_array() {
                                for upd in updates {
                                    let upd_id = upd["update_id"].as_i64().unwrap_or(0);
                                    // A hostd that handed over writes nothing: what it has not handled for sure is left
                                    // unconfirmed, and the successor's poll reads it (`runner::handoff`).
                                    if self.handed_over() {
                                        return;
                                    }
                                    self.handle_update(upd).await;
                                    if self.handed_over() {
                                        return;
                                    }
                                    offset = upd_id + 1;
                                }
                            }
                        }
                        Ok(v) => {
                            // i18n-ignore: log
                            eprintln!(
                                "atlas telegram: API error: {}",
                                v["description"].as_str().unwrap_or("?")
                            );
                            tokio::time::sleep(backoff).await;
                            backoff = (backoff * 2).min(MAX_BACKOFF);
                        }
                        Err(e) => {
                            // i18n-ignore: log
                            eprintln!("atlas telegram: parse error: {e}");
                            tokio::time::sleep(backoff).await;
                            backoff = (backoff * 2).min(MAX_BACKOFF);
                        }
                    }
                }
                Ok(Err(e)) => {
                    // i18n-ignore: log
                    eprintln!("atlas telegram: request error: {e}");
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
                Err(_timeout) => {
                    // Normal long-poll timeout; just retry immediately.
                }
            }
        }
    }

    pub(crate) async fn handle_update(&self, upd: &Value) {
        if let Some(cb) = upd.get("callback_query") {
            self.handle_callback(cb).await;
            return;
        }
        if let Some(msg) = upd.get("message") {
            self.handle_message(msg).await;
        }
    }

    async fn handle_callback(&self, cb: &Value) {
        let chat_id = cb["message"]["chat"]["id"].as_i64().unwrap_or(0);
        let msg_id = cb["message"]["message_id"].as_i64().unwrap_or(0);
        let data = cb["data"].as_str().unwrap_or("");

        // Format: "a:{req}:{1|0}[:{action hash}]" (`approval_data`)
        let parts: Vec<&str> = data.splitn(4, ':').collect();
        // Format: "v:{note}:{s|e|c}", a tap on the echo of a voice note (`voice_notes`).
        if parts.len() == 3 && parts[0] == "v" {
            self.handle_voice_tap(chat_id, msg_id, parts[1], parts[2])
                .await;
            return;
        }
        // Format: "f:{held message}:{n}", a tap on "Send to <crewmate>" under a message that named none (`first_mate`).
        if parts.len() == 3 && parts[0] == "f" {
            self.handle_pick_tap(chat_id, msg_id, parts[1], parts[2])
                .await;
            return;
        }
        // Format: "m:{crewmate}", a tap on "Make <crewmate> the first mate" (`first_mate`).
        if parts.len() == 2 && parts[0] == "m" {
            self.handle_make_first_mate_tap(chat_id, msg_id, parts[1])
                .await;
            return;
        }
        // Format: "r:{task}:{o|r|u}", the answer to a card (`send_card`): override, retry with the reasons, or retry
        // a task that waited for the crew to allow unattended engines.
        if parts.len() == 3 && parts[0] == "r" {
            self.answer_refusal(chat_id, msg_id, parts[1], parts[2])
                .await;
            return;
        }
        // Format: "b:{task}:{r|s}" and "c:{crewmate}:r", the answers to a budget notice: raise for today, stop the task.
        if parts.len() == 3 && matches!(parts[0], "b" | "c") {
            self.answer_budget(chat_id, msg_id, parts[0], parts[1], parts[2])
                .await;
            return;
        }
        // Format: "d:{task}:{a|n}", the answer to a delegation card: allow it, or deny it.
        if parts.len() == 3 && parts[0] == "d" {
            self.answer_delegation(chat_id, msg_id, parts[1], parts[2])
                .await;
            return;
        }
        if matches!(parts.len(), 3 | 4) && parts[0] == "a" {
            let req = parts[1];
            let allow = parts[2] == "1";
            let hash = parts.get(3).copied();
            let mut stale = false;
            let mut unreadable = false;
            // Set when this tap does not answer: why, in words (a role that cannot, or someone who was first).
            let mut turned_away: Option<String> = None;

            let answer_text = if allow {
                format!(
                    "✅ {}",
                    t_in!(self.lang(), "crew_telegram_approval_allowed")
                )
            } else {
                format!("❌ {}", t_in!(self.lang(), "crew_telegram_approval_denied"))
            };

            if let Some(hub) = self.hub() {
                let origin = format!("telegram:{chat_id}");
                // What a member's role may answer (a rail's hold is the owner's to allow), decided before anything is read.
                let allowed = crate::crew::members::check_origin(
                    &hub,
                    &origin,
                    crate::crew::members::Ability::Answer,
                )
                .and_then(|()| crate::crew::members::check_approve(&hub, &origin, req, allow));
                // Find the pane from pending approvals.
                let pending = hub.agents.pending_approvals();
                let pane = pending
                    .iter()
                    .find(|v| v["req"].as_str() == Some(req))
                    .and_then(|v| v["pane_key"].as_str())
                    .map(str::to_string);
                if let Err(refusal) = allowed {
                    turned_away = Some(self.said_of(refusal));
                } else if let Some(pane) = pane {
                    stale = hub.agents.check_action_hash(req, hash).is_err();
                    // A call whose input this chat could not read is never allowed from it, whatever a tap says.
                    if allow && hub.agents.input_omitted(req) {
                        unreadable = true;
                    } else if !stale
                        && hub
                            .agents
                            .answer(
                                &pane,
                                req,
                                crate::agents::Answer {
                                    hash_bound: hash.is_some(),
                                    ..crate::agents::Answer::person(allow, &origin)
                                },
                            )
                            .is_err()
                    {
                        // Somebody was first: the message says who, instead of a decision this tap did not make.
                        turned_away = crate::crew::routing::approval_answered(&hub, None, req)
                            .map(|a| self.answered_text(&a));
                    }
                } else {
                    turned_away = crate::crew::routing::approval_answered(&hub, None, req)
                        .map(|a| self.answered_text(&a));
                }
            }
            let answer_text = if let Some(why) = turned_away {
                why
            } else if unreadable {
                format!(
                    "⚠️ {}",
                    t_in!(self.lang(), "crew_telegram_input_allow_refused")
                )
            } else if stale {
                format!("⚠️ {}", t_in!(self.lang(), "crew_telegram_approval_stale"))
            } else {
                answer_text
            };

            // Edit the original message to show the decision.
            let token = self.config.lock().token.clone();
            if !token.is_empty() {
                let base = self.api_base.clone();
                let url = api_url(&base, &token, "editMessageText");
                let body = json!({
                    "chat_id": chat_id,
                    "message_id": msg_id,
                    "text": answer_text
                });
                let Some(client) = crate::crew::push::HTTP.as_ref() else {
                    return;
                };
                let _ = call(|| client.post(&url).json(&body)).await;
            }
        }
    }

    /// Replace the text of a message this bridge sent (and drop its buttons).
    async fn edit(&self, chat_id: i64, msg_id: i64, text: &str) {
        let token = self.config.lock().token.clone();
        if token.is_empty() {
            return;
        }
        let url = api_url(&self.api_base, &token, "editMessageText");
        let body = json!({"chat_id": chat_id, "message_id": msg_id, "text": text});
        if let Some(client) = crate::crew::push::HTTP.as_ref() {
            let _ = call(|| client.post(&url).json(&body)).await;
        }
    }

    /// "Already answered by Luan · 14:02": what a tap that came second reads, in the server's language.
    pub(crate) fn answered_text(&self, a: &crate::crew::routing::Answered) -> String {
        t_in!(
            self.lang(),
            "crew_telegram_already_answered",
            name = a.name.as_str(),
            time = crate::crew::routing::clock(a.at)
        )
    }

    /// "Answered by Luan · 14:02": what the message of a card somebody else answered becomes.
    pub(crate) fn answered_edit_text(&self, a: &crate::crew::routing::Answered) -> String {
        t_in!(
            self.lang(),
            "crew_telegram_answered_by",
            name = a.name.as_str(),
            time = crate::crew::routing::clock(a.at)
        )
    }

    /// Why a refusal of hostd (a role that cannot, a card somebody answered first) turned this chat away, in the
    /// server's language.
    fn said_of(&self, refusal: atlas_core::progress::Failure) -> String {
        match refusal {
            atlas_core::progress::Failure::Coded(c) if c.code == crate::crew::routing::ANSWERED => {
                crate::crew::routing::Answered::of_coded(&c)
                    .map(|a| self.answered_text(&a))
                    .unwrap_or_else(|| c.message.clone())
            }
            atlas_core::progress::Failure::Coded(c)
                if c.code == crate::crew::routing::END_USER_ONLY =>
            {
                t_in!(
                    self.lang(),
                    "crew_telegram_end_user_only",
                    who = crate::crew::notify::text::end_user_who(
                        self.lang(),
                        c.args.get("name").and_then(Value::as_str).unwrap_or("?"),
                        c.args.get("via").and_then(Value::as_str)
                    )
                )
            }
            atlas_core::progress::Failure::Coded(c)
                if c.code == crate::crew::members::FORBIDDEN =>
            {
                t_in!(
                    self.lang(),
                    "crew_telegram_role_refused",
                    role = c.args.get("role").and_then(Value::as_str).unwrap_or("?")
                )
            }
            other => String::from(other),
        }
    }

    /// Answer the card of `task_id` with `value` as this chat, through the same code as the apps: the role of the
    /// chat's member decides, the audit names them, and somebody who was first is told so.
    fn tap_card(&self, chat_id: i64, task_id: &str, value: &str) -> Tapped {
        let Some(hub) = self.hub() else {
            return Tapped::Gone;
        };
        if !self.is_linked(chat_id) {
            return Tapped::Gone;
        }
        let Some(crewmate) = hub
            .crew
            .store
            .list_crewmates()
            .into_iter()
            .find(|c| hub.crew.store.task(&c.id, task_id).is_some())
        else {
            return Tapped::Gone;
        };
        match crate::crew::handlers::tasks::action_answer(
            &hub,
            crewmate.id,
            task_id.to_string(),
            value.to_string(),
            vec![],
            None,
            &format!("telegram:{chat_id}"),
        ) {
            Ok(_) => Tapped::Done,
            Err(atlas_core::progress::Failure::Coded(c))
                if c.code == crate::crew::routing::ANSWERED
                    || c.code == crate::crew::members::FORBIDDEN =>
            {
                Tapped::Said(self.said_of(atlas_core::progress::Failure::Coded(c)))
            }
            Err(_) => Tapped::Gone,
        }
    }

    /// A tap on a refusal's button: answer the parked task `override` or `retry`, and edit the
    /// message to say what was chosen (or that the task no longer waits).
    async fn answer_refusal(&self, chat_id: i64, msg_id: i64, task_id: &str, tap: &str) {
        let override_it = tap == "o";
        let answer = if override_it {
            crate::crew::runner::REFUSAL_OVERRIDE
        } else {
            crate::crew::runner::REFUSAL_RETRY
        };
        let text = match self.tap_card(chat_id, task_id, answer) {
            Tapped::Done => tap_text(self.lang(), tap, true),
            Tapped::Gone => tap_text(self.lang(), tap, false),
            Tapped::Said(text) => text,
        };
        self.edit(chat_id, msg_id, &text).await;
    }

    /// A tap on a delegation card. It goes through the same code as the app's card (`crewmate_action_answer`) with this
    /// chat as the actor, so the audit (`delegation_decided`) names who decided; then the message says what happened.
    async fn answer_delegation(&self, chat_id: i64, msg_id: i64, task_id: &str, tap: &str) {
        // Only a linked chat decides what the crew's agents may ask of each other.
        let tapped = self.tap_card(
            chat_id,
            task_id,
            if tap == "a" {
                crate::crew::delegation::ALLOW
            } else {
                crate::crew::delegation::DENY
            },
        );
        let lang = self.lang();
        let text = match (tapped, tap) {
            (Tapped::Said(text), _) => text,
            (Tapped::Gone, _) => t_in!(lang, "crew_telegram_delegation_gone"),
            (Tapped::Done, "a") => t_in!(lang, "crew_telegram_delegation_allowed"),
            (Tapped::Done, _) => t_in!(lang, "crew_telegram_delegation_denied"),
        };
        self.edit(chat_id, msg_id, &text).await;
    }

    /// A tap on a budget notice. A raise and a stop go through the same code as the app's card (`crewmate_action_answer`
    /// and `budget::raise`) with this chat as the actor, so the audit names who raised; then the message says what
    /// happened, or that nothing waits on the budget any more.
    async fn answer_budget(&self, chat_id: i64, msg_id: i64, kind: &str, id: &str, tap: &str) {
        let origin = format!("telegram:{chat_id}");
        let tapped = match self.hub() {
            // Only a linked chat may spend or stop the crew's work, and a member's role decides whether theirs may.
            Some(hub) if self.is_linked(chat_id) && kind == "c" => {
                match crate::crew::members::check_origin(
                    &hub,
                    &origin,
                    crate::crew::members::Ability::Budgets,
                ) {
                    Err(refusal) => Tapped::Said(self.said_of(refusal)),
                    Ok(()) => {
                        let actor = crate::crew::actor::Actor::of(&hub, &origin);
                        if crate::crew::budget::raise(
                            &hub,
                            id,
                            crate::crew::budget::now(),
                            &actor,
                            &origin,
                        )
                        .is_empty()
                        {
                            Tapped::Gone
                        } else {
                            Tapped::Done
                        }
                    }
                }
            }
            Some(_) if kind == "c" => Tapped::Gone,
            _ => self.tap_card(
                chat_id,
                id,
                if tap == "r" {
                    crate::crew::budget::RAISE
                } else {
                    crate::crew::budget::STOP
                },
            ),
        };
        let lang = self.lang();
        let text = match (tapped, tap) {
            (Tapped::Said(text), _) => text,
            (Tapped::Gone, _) => t_in!(lang, "crew_telegram_budget_gone"),
            (Tapped::Done, "r") => t_in!(lang, "crew_telegram_budget_raised"),
            (Tapped::Done, _) => t_in!(lang, "crew_telegram_budget_stopped"),
        };
        self.edit(chat_id, msg_id, &text).await;
    }

    pub(crate) async fn handle_message(&self, msg: &Value) {
        let chat_id = msg["chat"]["id"].as_i64().unwrap_or(0);
        let text = msg["text"].as_str().unwrap_or("").trim();

        // /start <code>
        if let Some(rest) = text.strip_prefix("/start") {
            let code = rest.trim();
            let outcome = {
                let mut g = self.link.lock();
                match g.as_mut() {
                    Some(lc) if lc.expires > Instant::now() && lc.code == code => {
                        let member = lc.member.clone();
                        *g = None;
                        LinkAttempt::Linked(member)
                    }
                    Some(lc) if !code.is_empty() => {
                        lc.wrong += 1;
                        if lc.wrong >= MAX_WRONG_CODES {
                            // i18n-ignore: log
                            eprintln!(
                                "atlas telegram: {MAX_WRONG_CODES} wrong link codes; the code is invalidated, start a new link"
                            );
                            *g = None;
                        }
                        LinkAttempt::Wrong
                    }
                    _ => LinkAttempt::Wrong,
                }
            };
            if let LinkAttempt::Linked(member) = outcome {
                let hostname = crate::server::hostname();
                // A member removed since the code was made has nobody to link the chat to.
                let named = member.as_deref().map(|id| {
                    self.hub()
                        .and_then(|h| h.crew.members.get(id))
                        .map(|m| m.name)
                });
                let text = match (member, named) {
                    (Some(_), Some(None)) => {
                        self.reply(
                            chat_id,
                            &t_in!(self.lang(), "crew_telegram_link_code_invalid"),
                        )
                        .await;
                        return;
                    }
                    (Some(id), Some(Some(name))) => {
                        let _ = self.add_member_chat(chat_id, &id);
                        t_in!(
                            self.lang(),
                            "crew_telegram_linked_as",
                            hostname = hostname,
                            name = name
                        )
                    }
                    _ => {
                        let _ = self.add_chat(chat_id);
                        t_in!(self.lang(), "crew_telegram_linked", hostname = hostname)
                    }
                };
                self.reply(chat_id, &text).await;
            } else if code.is_empty() {
                self.reply(
                    chat_id,
                    &t_in!(self.lang(), "crew_telegram_link_code_missing"),
                )
                .await;
            } else {
                self.reply(
                    chat_id,
                    &t_in!(self.lang(), "crew_telegram_link_code_invalid"),
                )
                .await;
            }
            return;
        }

        // Only respond to linked chats.
        if !self.is_linked(chat_id) {
            return;
        }

        // A photo: its caption is the prompt.
        if msg["photo"].is_array() {
            self.handle_photo(chat_id, msg).await;
            return;
        }

        // A voice note: transcribed here, echoed, and only a tap on Send makes a task of it.
        if msg["voice"].is_object() || msg["audio"].is_object() {
            self.handle_voice(chat_id, msg).await;
            return;
        }

        // After a tap on Edit, the next plain message is the corrected text of that note.
        if self.take_correction(chat_id, text).await {
            return;
        }

        // `/ui <message>`: the same message, for a task that changes what people see (`Task.ui`).
        // `/readonly <message>`: the same message, for a task that only looks (`Task.read_only`); either command may come first.
        let (ui, text) = strip_ui(text);
        let (read_only, text) = strip_read_only(text);
        let (ui_after, text) = strip_ui(text);
        let ui = ui || ui_after;
        // A UI or a read-only task needs its message: a task with an empty prompt is never useful, so say how and queue nothing.
        if read_only && text.is_empty() {
            self.reply(chat_id, &t_in!(self.lang(), "crew_telegram_readonly_usage"))
                .await;
            return;
        }
        if ui && text.is_empty() {
            self.reply(chat_id, &t_in!(self.lang(), "crew_telegram_ui_usage"))
                .await;
            return;
        }

        // /mode: every crewmate's permission mode; `/mode [<crewmate>] <ask|edits|bypass>` changes one. Only a linked
        // chat gets here (the one above returns for any other), and that chat is the owner's.
        if text == "/mode" || text.starts_with("/mode ") {
            self.handle_mode(chat_id, text["/mode".len()..].trim())
                .await;
            return;
        }

        // /crewmates
        if text == "/crew" {
            if let Some(hub) = self.hub() {
                let crewmates = hub.crew.store.list_crewmates();
                if crewmates.is_empty() {
                    self.reply(chat_id, &t_in!(self.lang(), "crew_telegram_no_crewmates"))
                        .await;
                } else {
                    let lines: Vec<String> = crewmates
                        .iter()
                        .map(|b| format!("• {} ({})", b.name, b.agent))
                        .collect();
                    self.reply(chat_id, &lines.join("\n")).await;
                }
            }
            return;
        }

        // /task <name> <text>
        if let Some(rest) = text.strip_prefix("/task ") {
            let (name, prompt) = match rest.split_once(' ') {
                Some((n, p)) => (n.trim(), p.trim()),
                None => (rest.trim(), ""),
            };
            if prompt.is_empty() {
                self.reply(chat_id, &t_in!(self.lang(), "crew_telegram_task_usage"))
                    .await;
                return;
            }
            self.create_task(
                chat_id,
                name,
                prompt,
                &[],
                Marks {
                    ui,
                    dictated: false,
                    read_only,
                    command_id: telegram_command_id(chat_id, msg),
                },
            )
            .await;
            return;
        }

        // A message with no words (a sticker, a location) is no task.
        if text.is_empty() {
            return;
        }
        // Plain text names no crewmate: the first mate has it (`first_mate`).
        if let Some(crewmate) = self.first_mate_for(chat_id, msg).await {
            self.create_task_for(
                chat_id,
                &crewmate,
                text,
                &[],
                Marks {
                    ui,
                    dictated: false,
                    read_only,
                    command_id: telegram_command_id(chat_id, msg),
                },
            )
            .await;
        }
    }

    /// `/mode` (no arguments): each crewmate and its permission mode. `/mode [<crewmate>] <ask|edits|bypass>`:
    /// change one (the only crewmate when none is named), through the same command the apps use, so it is audited
    /// with this chat as the device, broadcast, and a call that waits is decided again at once.
    async fn handle_mode(&self, chat_id: i64, args: &str) {
        use crate::crew::store::Mode;
        let lang = self.lang();
        let Some(hub) = self.hub() else {
            return;
        };
        let label = |m: Mode| match m {
            Mode::Ask => t_in!(lang, "cmd_hostd_mode_ask"),
            Mode::Edits => t_in!(lang, "cmd_hostd_mode_edits"),
            Mode::Bypass => t_in!(lang, "cmd_hostd_mode_bypass"),
        };
        let crewmates = hub.crew.store.list_crewmates();
        if args.is_empty() {
            let text = if crewmates.is_empty() {
                t_in!(lang, "cmd_hostd_telegram_mode_none")
            } else {
                crewmates
                    .iter()
                    .map(|c| {
                        t_in!(
                            lang,
                            "cmd_hostd_telegram_mode_line",
                            name = c.name.as_str(),
                            mode = label(c.mode)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            self.reply(chat_id, &text).await;
            return;
        }
        // The last word is the mode; what comes before it names the crewmate.
        let (name, word) = match args.rsplit_once(char::is_whitespace) {
            Some((n, w)) => (n.trim(), w),
            None => ("", args),
        };
        let Ok(mode) = Mode::parse(word) else {
            self.reply(chat_id, &t_in!(lang, "cmd_hostd_telegram_mode_usage"))
                .await;
            return;
        };
        let target = if name.is_empty() {
            (crewmates.len() == 1).then(|| &crewmates[0])
        } else {
            crewmates.iter().find(|c| c.name.eq_ignore_ascii_case(name))
        };
        let Some(c) = target else {
            let text = if name.is_empty() {
                t_in!(lang, "cmd_hostd_telegram_mode_usage")
            } else {
                t_in!(lang, "cmd_hostd_telegram_mode_not_found", name = name)
            };
            self.reply(chat_id, &text).await;
            return;
        };
        let device = format!("telegram:{chat_id}");
        // A member's chat switches a mode only as far as their role goes: Ask and Edits are an operator's, Bypass the owner's.
        let ability = if mode == Mode::Bypass {
            crate::crew::members::Ability::Bypass
        } else {
            crate::crew::members::Ability::Mode
        };
        if let Err(refusal) = crate::crew::members::check_origin(&hub, &device, ability) {
            self.reply(chat_id, &self.said_of(refusal)).await;
            return;
        }
        let text = match crate::crew::approval::set_approval(&hub, &c.id, mode.as_str(), &device) {
            Ok(_) => t_in!(
                lang,
                "cmd_hostd_telegram_mode_set",
                name = c.name.as_str(),
                mode = label(mode)
            ),
            Err(why) => t_in!(
                lang,
                "cmd_hostd_telegram_mode_refused",
                why = String::from(why)
            ),
        };
        self.reply(chat_id, &text).await;
    }

    /// A photo message: the largest size Telegram made of it becomes the image of a task whose prompt is the
    /// caption (`/task <name> <text>` picks the crewmate; without it the first mate takes it). Telegram sends
    /// every size of one photo in one message, smallest first; an album is several messages.
    async fn handle_photo(&self, chat_id: i64, msg: &Value) {
        let Some(hub) = self.hub() else {
            return;
        };
        let crewmate = match photo_parts(msg).2 {
            Some(name) => {
                let found = hub
                    .crew
                    .store
                    .list_crewmates()
                    .into_iter()
                    .find(|b| b.name.eq_ignore_ascii_case(&name));
                let Some(found) = found else {
                    self.reply(
                        chat_id,
                        &t_in!(self.lang(), "crew_telegram_crewmate_not_found", name = name),
                    )
                    .await;
                    return;
                };
                found
            }
            None => match self.first_mate_for(chat_id, msg).await {
                Some(c) => c,
                None => return,
            },
        };
        self.deliver_photo(chat_id, msg, &crewmate).await;
    }

    /// The photo of `msg` as the image of a task of `crewmate`: its caption (after `/task <name>`, when it has one) is the
    /// prompt. Tells the chat when the file cannot be fetched. `true` when a task was queued.
    async fn deliver_photo(
        &self,
        chat_id: i64,
        msg: &Value,
        crewmate: &crate::crew::store::Crewmate,
    ) -> bool {
        let (ui, read_only, _, prompt) = photo_parts(msg);
        let Some(file_id) = msg["photo"]
            .as_array()
            .and_then(|sizes| {
                sizes.iter().max_by_key(|s| {
                    s["width"].as_u64().unwrap_or(0) * s["height"].as_u64().unwrap_or(0)
                })
            })
            .and_then(|s| s["file_id"].as_str())
        else {
            return false;
        };
        match self.download_file(file_id).await {
            Ok(bytes) => {
                let image = crate::crew::attachments::Incoming {
                    name: format!("telegram-{}.jpg", msg["message_id"].as_i64().unwrap_or(0)),
                    bytes,
                };
                self.create_task_for(
                    chat_id,
                    crewmate,
                    &prompt,
                    &[image],
                    Marks {
                        ui,
                        dictated: false,
                        read_only,
                        command_id: telegram_command_id(chat_id, msg),
                    },
                )
                .await
            }
            Err(e) => {
                self.reply(
                    chat_id,
                    &t_in!(self.lang(), "crew_telegram_photo_fetch_failed", reason = e),
                )
                .await;
                false
            }
        }
    }

    /// The bytes of a Telegram file: `getFile` for its path, then the file endpoint. Through the same base URL
    /// and `/bot<token>/` segment as every other call (`api_url`, `file_url`), never more than the image cap.
    async fn download_file(&self, file_id: &str) -> Result<Vec<u8>, String> {
        self.download_limited(file_id, crate::crew::attachments::MAX_BYTES)
            .await
    }

    /// [`download_file`](Self::download_file) with the cap of the caller (a voice note may be 20 MB). Err starts
    /// with `over ` when the file is larger than `max`.
    async fn download_limited(&self, file_id: &str, max: usize) -> Result<Vec<u8>, String> {
        let over = || format!("over {} MiB", max / (1024 * 1024));
        let token = self.config.lock().token.clone();
        if token.is_empty() {
            return Err("no token".into());
        }
        let client = crate::crew::push::HTTP
            .as_ref()
            .ok_or_else(|| "no http client".to_string())?;
        let info: Value = client
            .post(api_url(&self.api_base, &token, "getFile"))
            .json(&json!({"file_id": file_id}))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let path = info["result"]["file_path"]
            .as_str()
            .filter(|_| info["ok"] == true)
            .ok_or_else(|| "getFile refused".to_string())?;
        // Telegram says how big it is before it is downloaded: refuse an oversize file without fetching it.
        if info["result"]["file_size"].as_u64().unwrap_or(0) > max as u64 {
            return Err(over());
        }
        let mut resp = client
            .get(file_url(&self.api_base, &token, path))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > max {
                return Err(over());
            }
        }
        Ok(bytes)
    }

    /// A task of the crewmate called `crewmate_name`.
    async fn create_task(
        &self,
        chat_id: i64,
        crewmate_name: &str,
        prompt: &str,
        images: &[crate::crew::attachments::Incoming],
        marks: Marks,
    ) {
        let Some(hub) = self.hub() else {
            return;
        };
        let crewmates = hub.crew.store.list_crewmates();
        let Some(crewmate) = crewmates
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(crewmate_name))
        else {
            self.reply(
                chat_id,
                &t_in!(
                    self.lang(),
                    "crew_telegram_crewmate_not_found",
                    name = crewmate_name
                ),
            )
            .await;
            return;
        };
        self.create_task_for(chat_id, crewmate, prompt, images, marks)
            .await;
    }

    /// A task of `crewmate` for the chat, and the reply that says who has it. `true` when one was queued (not refused, not
    /// a repeat of a message already taken).
    async fn create_task_for(
        &self,
        chat_id: i64,
        crewmate: &crate::crew::store::Crewmate,
        prompt: &str,
        images: &[crate::crew::attachments::Incoming],
        marks: Marks,
    ) -> bool {
        let Some(hub) = self.hub() else {
            return false;
        };
        let origin = format!("telegram:{chat_id}");
        // A member's chat makes tasks only if their role does.
        if let Err(refusal) =
            crate::crew::members::check_origin(&hub, &origin, crate::crew::members::Ability::Task)
        {
            self.reply(chat_id, &self.said_of(refusal)).await;
            return false;
        }
        // An archived crewmate takes no tasks (a paused one does: the task waits).
        if hub.crew.is_archived(&crewmate.id) {
            self.reply(
                chat_id,
                &t_in!(
                    self.lang(),
                    "crew_telegram_not_queued",
                    reason = crate::crew::handlers::status::archived(&crewmate.id).message
                ),
            )
            .await;
            return false;
        }
        let max = crate::crew::handlers::tasks::MAX_PROMPT_CHARS;
        if prompt.chars().count() > max {
            self.reply(
                chat_id,
                &t_in!(self.lang(), "crew_telegram_prompt_too_long", max = max),
            )
            .await;
            return false;
        }
        // The same Telegram message twice (the poll's offset is lost on a restart, so an update can come again)
        // is one task: its id is the command id (`crew::store::receipts`).
        // Saved by a hostd that stopped before it recorded the receipt: the task itself says which message made it.
        if let Some(id) = &marks.command_id
            && hub
                .crew
                .store
                .read_tasks(&crewmate.id, 50)
                .iter()
                .any(|t| t.command_id.as_ref() == Some(id))
        {
            return false;
        }
        let made = hub.crew.store.once(
            &crewmate.id,
            marks.command_id.as_deref(),
            "crewmate_task",
            || {
                let mut task = crate::crew::store::Task::new("telegram", prompt);
                // The chat is the subject of `session: per_subject`: what is said in it carries on one conversation.
                task.subject = Some(format!("telegram:{chat_id}"));
                task.ui = marks.ui;
                task.dictated = marks.dictated;
                task.read_only = marks.read_only;
                task.command_id.clone_from(&marks.command_id);
                // On a server with members the task names the person behind this chat.
                crate::crew::members::made(&hub, &mut task, &crewmate.id, &origin);
                // A photo of the chat is shown as one.
                if let Some(other) = images
                    .iter()
                    .find(|i| crate::crew::attachments::sniff(&i.bytes).is_none())
                {
                    let why = crate::crew::attachments::not_a_picture(&other.name);
                    return Err(NotQueued::Attach(String::from(why)));
                }
                crate::crew::attachments::attach(&hub.crew.store, &crewmate.id, &mut task, images)
                    .map_err(|e| NotQueued::Attach(String::from(e)))?;
                if let Err(e) = hub.crew.store.append_task(&crewmate.id, &task) {
                    // tree-access: attachments of a task hostd just made, under the crew store (task.id is hostd's own)
                    let _ = std::fs::remove_dir_all(crate::crew::attachments::task_dir(
                        &hub.crew.store,
                        &crewmate.id,
                        &task.id,
                    ));
                    return Err(NotQueued::Append(e.to_string()));
                }
                let id = task.id.clone();
                Ok((task, id))
            },
        );
        let task = match made {
            Ok(Done::Acted(task)) => task,
            // Already queued by the first copy, which told the chat.
            Ok(Done::Repeat(_)) => return false,
            Err(NotQueued::Attach(reason) | NotQueued::Id(reason)) => {
                self.reply(
                    chat_id,
                    &t_in!(self.lang(), "crew_telegram_not_queued", reason = reason),
                )
                .await;
                return false;
            }
            Err(NotQueued::Append(error)) => {
                self.reply(
                    chat_id,
                    &t_in!(self.lang(), "crew_telegram_task_error", error = error),
                )
                .await;
                return false;
            }
        };
        let task_id = task.id.clone();
        // "Queued" goes out before the task can run: a task that fails at once (no engine binary) reports its failure
        // to the same chat, and the owner read "failed" before "queued" (seen on CI, #900).
        let queued = if task.read_only {
            t_in!(
                self.lang(),
                "crew_telegram_task_queued_read_only",
                name = crewmate.name.as_str(),
                id = task_id
            )
        } else {
            t_in!(
                self.lang(),
                "crew_telegram_task_queued",
                name = crewmate.name.as_str(),
                id = task_id
            )
        };
        self.reply(chat_id, &queued).await;
        crate::crew::runner::enqueue(&hub, &hub.crew.store, crewmate, task);
        hub.broadcast(super::events::task(&crewmate.id, None));
        true
    }

    async fn reply(&self, chat_id: i64, text: &str) {
        let token = self.config.lock().token.clone();
        if token.is_empty() {
            return;
        }
        let base = self.api_base.clone();
        let url = api_url(&base, &token, "sendMessage");
        let body = json!({"chat_id": chat_id, "text": text});
        let Some(client) = crate::crew::push::HTTP.as_ref() else {
            return;
        };
        let _ = call(|| client.post(&url).json(&body)).await;
    }
}

/// What marks a task made from a Telegram message, and the id that makes a repeat of the message harmless.
struct Marks {
    ui: bool,
    dictated: bool,
    read_only: bool,
    command_id: Option<String>,
}

/// Why a Telegram message did not become a task.
enum NotQueued {
    Id(String),
    Attach(String),
    Append(String),
}

impl From<String> for NotQueued {
    fn from(s: String) -> Self {
        Self::Id(s)
    }
}

/// The command id of a task made from `msg`: Telegram's message ids are unique per chat.
fn telegram_command_id(chat_id: i64, msg: &Value) -> Option<String> {
    msg["message_id"]
        .as_i64()
        .map(|m| format!("telegram:{chat_id}:{m}"))
}

/// A message's leading `/ui` and `/readonly`, in either order: `(ui, read_only, the rest)`.
fn strip_marks(text: &str) -> (bool, bool, &str) {
    let (ui, text) = strip_ui(text);
    let (read_only, text) = strip_read_only(text);
    let (ui_after, text) = strip_ui(text);
    (ui || ui_after, read_only, text)
}

/// What a photo message says: `(ui, read_only, the crewmate its caption names (/task <name>), the prompt)`. No caption, or none
/// after the name: "Look at the attached image."
fn photo_parts(msg: &Value) -> (bool, bool, Option<String>, String) {
    let (ui, read_only, caption) = strip_marks(msg["caption"].as_str().unwrap_or("").trim());
    let (name, prompt) = match caption.strip_prefix("/task ") {
        Some(rest) => match rest.split_once(' ') {
            Some((n, p)) => (Some(n.trim().to_string()), p.trim()),
            None => (Some(rest.trim().to_string()), ""),
        },
        None => (None, caption),
    };
    let prompt = if prompt.is_empty() {
        "Look at the attached image."
    } else {
        prompt
    };
    (ui, read_only, name, prompt.to_string())
}

/// What the card message becomes after the tap `tap` (`o`, `r` or `u`, see `handle_callback`).
fn tap_text(lang: &str, tap: &str, delivered: bool) -> String {
    if tap == "u" && delivered {
        t_in!(lang, "crew_telegram_unattended_retrying")
    } else {
        refusal_text(lang, delivered, tap == "o")
    }
}

/// What a tap on a card's button did.
enum Tapped {
    Done,
    /// The card no longer waits, or the chat may not answer it at all.
    Gone,
    /// It was turned away, and this says why (a role that cannot, somebody who was first).
    Said(String),
}

/// What a card says on Telegram.
pub(crate) enum CardBody<'a> {
    /// A refusal or a missing proof: the reasons, as the guards wrote them.
    Reasons(&'a [String]),
    /// A task that did not start because its engine cannot ask and it is not the owner's.
    Unattended { engine: &'a str },
    /// A text that is already worded: the budget notice (`notify::text`).
    Text(&'a str),
}

/// The buttons under a card: the guards' cards offer Override and Retry; a task waiting for the crew's opt-in only
/// Retry (accepting work that never ran makes no sense: the way out is the policy).
#[derive(Clone, Copy)]
pub(crate) enum CardButtons {
    OverrideRetry,
    RetryOnly,
    /// A task parked on a budget card: Raise for today (`b:<task>:r`) and Stop (`b:<task>:s`).
    BudgetTask,
    /// A crewmate at a budget limit with no task parked (a skipped start, a turn that used the limit up): Raise for
    /// today only (`c:<crewmate>:r`).
    BudgetCrewmate,
    /// A delegation the policy holds for the owner: Allow (`d:<task>:a`) and Deny (`d:<task>:n`).
    Delegation,
}

/// What the card message of a refused task becomes after a tap: the answer taken, or that nothing waits.
fn refusal_text(lang: &str, delivered: bool, override_it: bool) -> String {
    match (delivered, override_it) {
        (false, _) => t_in!(lang, "crew_telegram_refusal_gone"),
        (true, true) => t_in!(lang, "crew_telegram_refusal_overridden"),
        (true, false) => t_in!(lang, "crew_telegram_refusal_retrying"),
    }
}

#[cfg(test)]
mod tests {
    use super::{TelegramBridge, To};
    use serde_json::{Value, json};
    use std::time::Duration;

    /// A Telegram API that is there and hangs up at once. `reply` is fire-and-forget, so what the tests need is
    /// an answer, not a bot. A closed port (`127.0.0.1:1`) is NOT that on Windows: a connect to a port nobody
    /// listens on is retried by the stack for about 2 s, so each reply of a 20-iteration test cost 2 s (a 42 s
    /// test in the Windows job's JUnit report, #520), where Linux refuses at once.
    fn closed_api() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                drop(s);
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    #[test]
    fn start_link_generates_six_digit_code() {
        let tmp = tempfile::tempdir().unwrap();
        let b =
            TelegramBridge::new_with_api(tmp.path().to_path_buf(), "http://localhost".to_string());
        let code = b.start_link(None);
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(b.link_code(), Some(code));
    }

    #[test]
    fn expired_link_code_returns_none() {
        let tmp = tempfile::tempdir().unwrap();
        let b =
            TelegramBridge::new_with_api(tmp.path().to_path_buf(), "http://localhost".to_string());
        let _code = b.start_link(None);
        if let Some(lc) = &mut *b.link.lock() {
            lc.expires = std::time::Instant::now() - Duration::from_secs(1);
        }
        assert_eq!(b.link_code(), None);
    }

    #[test]
    fn unlinked_chat_is_not_answerable() {
        let tmp = tempfile::tempdir().unwrap();
        let b =
            TelegramBridge::new_with_api(tmp.path().to_path_buf(), "http://localhost".to_string());
        assert!(!b.has_linked_chat());
    }

    #[test]
    fn callback_data_parsing_allow_and_deny() {
        let data = "a:req123:1";
        let parts: Vec<&str> = data.splitn(3, ':').collect();
        assert_eq!(parts, ["a", "req123", "1"]);
        assert!(parts[2] == "1");

        let data2 = "a:req456:0";
        let parts2: Vec<&str> = data2.splitn(3, ':').collect();
        assert!(parts2[2] != "1");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn start_code_links_chat_via_handle_update() {
        let tmp = tempfile::tempdir().unwrap();
        let b = std::sync::Arc::new(TelegramBridge::new_with_api(
            tmp.path().to_path_buf(),
            closed_api(),
        ));
        {
            b.config.lock().token = "tok".to_string();
        }
        let code = b.start_link(None);
        assert_eq!(code.len(), 6);

        let update = serde_json::json!({
            "update_id": 1,
            "message": {
                "message_id": 1,
                "chat": {"id": 42},
                "text": format!("/start {code}"),
                "from": {"id": 99, "is_bot": false, "first_name": "T"}
            }
        });
        b.handle_update(&update).await;
        assert!(b.has_linked_chat(), "chat 42 should be linked after /start");
    }

    /// A `/start <text>` from `chat` as the poll loop would hand it over.
    async fn start_from(b: &TelegramBridge, chat: i64, text: &str) {
        b.handle_update(&serde_json::json!({
            "update_id": 1,
            "message": {"message_id": 1, "chat": {"id": chat}, "text": format!("/start {text}")}
        }))
        .await;
    }

    fn bridge(tmp: &tempfile::TempDir) -> TelegramBridge {
        let b = TelegramBridge::new_with_api(tmp.path().to_path_buf(), closed_api());
        b.config.lock().token = "tok".to_string();
        b
    }

    // Crew review P0, PR #106 comment 6874910355: the 6-digit code (10 min) had no attempt limit, so
    // a stranger could try a million codes and link their chat, which can queue tasks and approve
    // every tool call. After 5 wrong codes, from any chats, the live code dies: even the right one
    // is refused until the owner starts a new link.
    #[tokio::test(flavor = "multi_thread")]
    async fn five_wrong_codes_kill_the_link_code_even_for_the_right_one() {
        let tmp = tempfile::tempdir().unwrap();
        let b = bridge(&tmp);
        let code = b.start_link(None);
        let wrong = if code == "000000" { "000001" } else { "000000" };

        // Spread over several chats: the limit is on the code, not on a chat.
        for chat in 1..=5 {
            start_from(&b, 100 + chat, wrong).await;
        }
        assert_eq!(b.link_code(), None, "the code must be invalidated");

        start_from(&b, 7, &code).await;
        assert!(
            !b.has_linked_chat(),
            "the right code after the lockout must not link"
        );

        // A new link starts clean: its code works, and the earlier failures do not carry over.
        let fresh = b.start_link(None);
        start_from(&b, 7, &fresh).await;
        assert!(b.has_linked_chat(), "a new link must work again");
    }

    // The edge of the same rule: four wrong codes still leave the code alive (a typo is not an attack),
    // and a right one links.
    #[tokio::test(flavor = "multi_thread")]
    async fn four_wrong_codes_leave_the_code_usable() {
        let tmp = tempfile::tempdir().unwrap();
        let b = bridge(&tmp);
        let code = b.start_link(None);
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..4 {
            start_from(&b, 5, wrong).await;
        }
        assert_eq!(b.link_code().as_deref(), Some(code.as_str()));
        start_from(&b, 5, &code).await;
        assert!(b.has_linked_chat());
    }

    // Without any link in progress there is nothing to guess: /start with a code is refused, and
    // those attempts must not poison the next link.
    #[tokio::test(flavor = "multi_thread")]
    async fn start_without_a_link_in_progress_never_links_and_does_not_poison_the_next_one() {
        let tmp = tempfile::tempdir().unwrap();
        let b = bridge(&tmp);
        for _ in 0..20 {
            start_from(&b, 9, "123456").await;
        }
        assert!(!b.has_linked_chat());
        let code = b.start_link(None);
        start_from(&b, 9, &code).await;
        assert!(b.has_linked_chat());
    }

    #[tokio::test]
    async fn unlinked_chat_message_returns_quickly() {
        let tmp = tempfile::tempdir().unwrap();
        let b = TelegramBridge::new_with_api(tmp.path().to_path_buf(), closed_api());
        {
            b.config.lock().token = "tok".to_string();
        }
        let msg = serde_json::json!({
            "message_id": 1,
            "chat": {"id": 999},
            "text": "hello"
        });
        // No linked chats — message should be ignored without any network call.
        tokio::time::timeout(
            std::time::Duration::from_millis(200),
            b.handle_message(&msg),
        )
        .await
        .expect("handle_message for unlinked chat must not block");
    }

    // Incident (Bot -> Crew rename): a codemod rewrote the API path to `/crewmate<token>/…`, which
    // Telegram answers with 404, so no message would ever leave. `/bot<token>/<method>` is Telegram's
    // Bot API, not our vocabulary. A fake Telegram records the path the bridge really requests.
    #[tokio::test(flavor = "multi_thread")]
    async fn messages_go_to_telegrams_bot_api_path() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let api = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", api.local_addr().unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let b = TelegramBridge::new_with_api(tmp.path().to_path_buf(), base);
        {
            let mut cfg = b.config.lock();
            cfg.token = "123:abc".to_string();
            cfg.chats = vec![42];
        }
        b.send_message(To::chats(&[42]), "done");
        let (mut s, _) = tokio::time::timeout(atlas_core::scaling::HANG, api.accept())
            .await
            .expect("the bridge never called the Telegram API")
            .unwrap();
        let mut buf = vec![0u8; 4096];
        let n = s.read(&mut buf).await.unwrap();
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 11\r\n\r\n{\"ok\":true}")
            .await;
        let request_line = String::from_utf8_lossy(&buf[..n])
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        assert_eq!(request_line, "POST /bot123:abc/sendMessage HTTP/1.1");
    }

    /// One request a bridge made to the fake Telegram on `api`: `(request line, JSON body)`.
    async fn telegram_call(api: &tokio::net::TcpListener) -> (String, Value) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut s, _) = tokio::time::timeout(atlas_core::scaling::HANG, api.accept())
            .await
            .expect("the bridge never called the Telegram API")
            .unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let (head, body) = loop {
            let n = s.read(&mut chunk).await.unwrap();
            assert!(n > 0, "the request ended before its body");
            buf.extend_from_slice(&chunk[..n]);
            let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&buf[..end]).to_string();
            let len = head
                .to_lowercase()
                .lines()
                .find_map(|l| l.strip_prefix("content-length: ").map(str::to_string))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if buf.len() >= end + 4 + len {
                break (head, buf[end + 4..end + 4 + len].to_vec());
            }
        };
        let _ = s
            .write_all(
                b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 11\r\n\r\n{\"ok\":true}",
            )
            .await;
        let request_line = head.lines().next().unwrap_or("").to_string();
        (request_line, serde_json::from_slice(&body).unwrap())
    }

    /// A bridge linked to chat 42 that talks to a fake Telegram, and speaks `lang` whatever the machine is set to.
    async fn bridge_speaking(
        lang: &'static str,
    ) -> (TelegramBridge, tokio::net::TcpListener, tempfile::TempDir) {
        let api = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let b = TelegramBridge::new_with_api(
            tmp.path().to_path_buf(),
            format!("http://{}", api.local_addr().unwrap()),
        )
        .with_lang(lang);
        {
            let mut cfg = b.config.lock();
            cfg.token = "123:abc".to_string();
            cfg.chats = vec![42];
        }
        (b, api, tmp)
    }

    // The three endings of a refused task's card, in each language of the catalog.
    #[test]
    fn the_card_message_after_a_tap_speaks_the_server_language() {
        use super::refusal_text;
        for (lang, gone, overridden, retrying) in [
            (
                "en",
                "This task is no longer waiting.",
                "Overridden: the work is accepted.",
                "Retrying with the reasons.",
            ),
            (
                "pt-BR",
                "Esta tarefa não está mais esperando.",
                "Trabalho aceito mesmo assim.",
                "Nova tentativa com os motivos.",
            ),
        ] {
            assert_eq!(refusal_text(lang, false, true), gone, "{lang}");
            assert_eq!(refusal_text(lang, false, false), gone, "{lang}");
            assert_eq!(refusal_text(lang, true, true), overridden, "{lang}");
            assert_eq!(refusal_text(lang, true, false), retrying, "{lang}");
        }
    }

    // An approval whose input was left out of the event (too large) cannot be read in a chat: the message says where to read it and
    // offers Deny only, in the chat's language.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_approval_whose_input_is_too_large_to_show_offers_deny_only() {
        for (lang, words, deny) in [
            ("en", "too large to show here", "Deny"),
            ("pt-BR", "grande demais para mostrar aqui", "Negar"),
        ] {
            let (b, api, _tmp) = bridge_speaking(lang).await;
            b.send_approval(
                To::chats(&[42]),
                "Ana",
                "Bash",
                &json!(null),
                Some((5_000_000, "ab".repeat(32).as_str())),
                "req1",
                "0123456789abcdef0123456789abcdef",
            );
            let (_, body) = telegram_call(&api).await;
            let text = body["text"].as_str().unwrap();
            assert!(text.contains(words), "{lang}: {text}");
            assert!(!text.contains("null"), "{lang}: {text}");
            let keyboard = body["reply_markup"]["inline_keyboard"].as_array().unwrap();
            let buttons: Vec<&Value> = keyboard
                .iter()
                .flat_map(|r| r.as_array().unwrap())
                .collect();
            assert_eq!(buttons.len(), 1, "{lang}: {buttons:?}");
            assert_eq!(buttons[0]["text"], deny, "{lang}");
            assert_eq!(
                buttons[0]["callback_data"],
                "a:req1:0:0123456789abcdef0123456789abcdef"
            );
        }
    }

    // The approval request and the labels of its buttons follow the server language; the tool id, its input
    // and the `callback_data` the poll loop parses stay as they are.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_approval_request_and_its_buttons_speak_the_server_language() {
        for (lang, text, allow, deny) in [
            (
                "en",
                "*Ana* wants to run `Bash`\n```\n{\n  \"cmd\": \"ls\"\n}\n```",
                "Allow",
                "Deny",
            ),
            (
                "pt-BR",
                "*Ana* quer executar `Bash`\n```\n{\n  \"cmd\": \"ls\"\n}\n```",
                "Permitir",
                "Negar",
            ),
        ] {
            let (b, api, _tmp) = bridge_speaking(lang).await;
            b.send_approval(
                To::chats(&[42]),
                "Ana",
                "Bash",
                &json!({"cmd": "ls"}),
                None,
                "req1",
                "0123456789abcdef0123456789abcdef",
            );
            let (_, body) = telegram_call(&api).await;
            assert_eq!(body["text"], text, "{lang}");
            let row = &body["reply_markup"]["inline_keyboard"][0];
            assert_eq!(row[0]["text"], allow, "{lang}");
            assert_eq!(row[1]["text"], deny, "{lang}");
            // The tap carries the hash of the call the message shows, inside Telegram's 64 bytes.
            assert_eq!(
                row[0]["callback_data"],
                "a:req1:1:0123456789abcdef0123456789abcdef"
            );
            assert_eq!(
                row[1]["callback_data"],
                "a:req1:0:0123456789abcdef0123456789abcdef"
            );
        }
    }

    // The "needs you" message and its Override / Retry buttons follow the server language; the guards'
    // reasons come as the guards wrote them.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_card_message_and_its_buttons_speak_the_server_language() {
        let reasons = vec!["no tests ran".to_string(), "sem capturas".to_string()];
        for (lang, text, over, retry) in [
            (
                "en",
                "Ana: this work needs you\n\n- no tests ran\n- sem capturas",
                "Override",
                "Retry with reasons",
            ),
            (
                "pt-BR",
                "Ana: este trabalho precisa de você\n\n- no tests ran\n- sem capturas",
                "Aceitar mesmo assim",
                "Tentar novamente com os motivos",
            ),
        ] {
            let (b, api, _tmp) = bridge_speaking(lang).await;
            b.send_card(
                To::chats(&[42]),
                "Ana",
                "crewmate-id",
                "t1",
                super::CardBody::Reasons(&reasons),
                super::CardButtons::OverrideRetry,
            );
            let (_, body) = telegram_call(&api).await;
            assert_eq!(body["text"], text, "{lang}");
            let row = &body["reply_markup"]["inline_keyboard"][0];
            assert_eq!(row[0]["text"], over, "{lang}");
            assert_eq!(row[1]["text"], retry, "{lang}");
            assert_eq!(row[0]["callback_data"], "r:t1:o");
            assert_eq!(row[1]["callback_data"], "r:t1:r");
        }
    }

    // The card of a task that waited for the crew's opt-in (#687): the engine and the exact step in the message,
    // Retry the only button, and the tap edits the message in the server language.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_unattended_card_names_the_engine_and_the_opt_in_and_offers_only_retry() {
        let command = r#"crew_policy_set {"scope": "crew", "allow_unattended_engines": true}"#;
        for (lang, text, retry, retrying) in [
            (
                "en",
                format!(
                    "Ana: a task did not start\n\ncodex cannot ask for approval, so nothing in the crew's policy can hold what it does, and this task is not yours (a schedule, another crewmate or an outside event started it). To let such tasks run, turn on allow_unattended_engines in the crew policy: {command}. Then tap Retry."
                ),
                "Retry",
                "Retrying: the task runs if the crew policy allows unattended engines now.",
            ),
            (
                "pt-BR",
                format!(
                    "Ana: uma tarefa não começou\n\nO codex não consegue pedir aprovação, então nada na política do crew pode conter o que ele faz, e esta tarefa não é sua (um agendamento, outro crewmate ou um evento externo a iniciou). Para permitir essas tarefas, ative allow_unattended_engines na política do crew: {command}. Depois, toque em Tentar novamente."
                ),
                "Tentar novamente",
                "Tentando de novo: a tarefa roda se a política do crew já permitir engines sem aprovação.",
            ),
        ] {
            let (b, api, _tmp) = bridge_speaking(lang).await;
            b.send_card(
                To::chats(&[42]),
                "Ana",
                "crewmate-id",
                "t1",
                super::CardBody::Unattended { engine: "codex" },
                super::CardButtons::RetryOnly,
            );
            let (_, body) = telegram_call(&api).await;
            assert_eq!(body["text"], text.as_str(), "{lang}");
            let row = body["reply_markup"]["inline_keyboard"][0]
                .as_array()
                .unwrap();
            assert_eq!(row.len(), 1, "{lang}: no Override here: {row:?}");
            assert_eq!(row[0]["text"], retry, "{lang}");
            assert_eq!(row[0]["callback_data"], "r:t1:u");

            assert_eq!(super::tap_text(lang, "u", true), retrying, "{lang}");
            // A task that no longer waits says so, whatever was tapped.
            assert_eq!(
                super::tap_text(lang, "u", false),
                super::refusal_text(lang, false, false),
                "{lang}"
            );
        }
    }

    fn uuid_like() -> String {
        "x".repeat(36)
    }

    // The budget notice carries its answers in the server language: Raise for today, and Stop when a task is parked.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_budget_notice_has_raise_and_stop_buttons_in_the_server_language() {
        for (lang, raise, stop) in [
            ("en", "Raise for today", "Stop task"),
            ("pt-BR", "Aumentar por hoje", "Interromper tarefa"),
        ] {
            let (b, api, _tmp) = bridge_speaking(lang).await;
            b.send_card(
                To::chats(&[42]),
                "Ana",
                "crewmate-id",
                "t1",
                super::CardBody::Text("Ana reached its limit"),
                super::CardButtons::BudgetTask,
            );
            let (_, body) = telegram_call(&api).await;
            assert_eq!(body["text"], "Ana reached its limit");
            let row = body["reply_markup"]["inline_keyboard"][0]
                .as_array()
                .unwrap();
            assert_eq!(row.len(), 2, "{lang}: {row:?}");
            assert_eq!(
                (row[0]["text"].as_str(), row[0]["callback_data"].as_str()),
                (Some(raise), Some("b:t1:r")),
                "{lang}"
            );
            assert_eq!(
                (row[1]["text"].as_str(), row[1]["callback_data"].as_str()),
                (Some(stop), Some("b:t1:s")),
                "{lang}"
            );
            // With no task parked only the raise is offered, by crewmate.
            let (b, api, _tmp) = bridge_speaking(lang).await;
            b.send_card(
                To::chats(&[42]),
                "Ana",
                "crewmate-id",
                "",
                super::CardBody::Text("x"),
                super::CardButtons::BudgetCrewmate,
            );
            let (_, body) = telegram_call(&api).await;
            let row = body["reply_markup"]["inline_keyboard"][0]
                .as_array()
                .unwrap();
            assert_eq!(row.len(), 1);
            assert_eq!(row[0]["callback_data"], "c:crewmate-id:r");
            // Telegram refuses callback data past 64 bytes: a task id is a UUID.
            assert!(format!("b:{}:r", uuid_like()).len() <= 64);
        }
    }

    // What the owner types is answered in the server language, and the words he types (`/start`, `/task`,
    // `/ui`) stay as they are inside the sentence.
    #[tokio::test(flavor = "multi_thread")]
    async fn replies_to_the_owners_messages_speak_the_server_language() {
        let hostname = crate::server::hostname();
        let message = |text: &str| json!({"message_id": 1, "chat": {"id": 42}, "text": text});
        for (lang, replies) in [
            (
                "en",
                [
                    (
                        "/task Ana",
                        "Usage: /task <crewmate-name> <prompt>".to_string(),
                    ),
                    (
                        "/ui",
                        "Usage: /ui <message>, or /ui /task <crewmate-name> <message>".to_string(),
                    ),
                    ("/start", "Send your link code: /start <code>".to_string()),
                    (
                        "/start 999999",
                        "Code not accepted: it is wrong or has expired.".to_string(),
                    ),
                ],
            ),
            (
                "pt-BR",
                [
                    (
                        "/task Ana",
                        "Uso: /task <nome-do-crewmate> <prompt>".to_string(),
                    ),
                    (
                        "/ui",
                        "Uso: /ui <mensagem> ou /ui /task <nome-do-crewmate> <mensagem>"
                            .to_string(),
                    ),
                    (
                        "/start",
                        "Envie seu código de vinculação: /start <código>".to_string(),
                    ),
                    (
                        "/start 999999",
                        "Código não aceito: está errado ou expirou.".to_string(),
                    ),
                ],
            ),
        ] {
            let (b, api, _tmp) = bridge_speaking(lang).await;
            for (text, want) in replies {
                let msg = message(text);
                let (_, call) = tokio::join!(b.handle_message(&msg), telegram_call(&api));
                assert_eq!(call.1["text"], want.as_str(), "{lang} {text}");
            }
        }

        // A correct link code: the name of this computer goes in as it is.
        for (lang, want) in [
            ("en", format!("Linked to {hostname}.")),
            ("pt-BR", format!("Vinculado a {hostname}.")),
        ] {
            let (b, api, _tmp) = bridge_speaking(lang).await;
            let code = b.start_link(None);
            let msg = message(&format!("/start {code}"));
            let (_, call) = tokio::join!(b.handle_message(&msg), telegram_call(&api));
            assert_eq!(call.1["text"], want.as_str(), "{lang}");
        }
    }

    // A tap on a button edits the message it was under, in the server language: the decision of an approval
    // (a mark before it) and the end of a refused task's card.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_edit_after_a_button_tap_speaks_the_server_language() {
        let tap =
            |data: &str| json!({"message": {"chat": {"id": 42}, "message_id": 7}, "data": data});
        for (lang, allowed, denied, gone) in [
            (
                "en",
                "✅ Allowed",
                "❌ Denied",
                "This task is no longer waiting.",
            ),
            (
                "pt-BR",
                "✅ Permitido",
                "❌ Negado",
                "Esta tarefa não está mais esperando.",
            ),
        ] {
            for (data, want) in [
                ("a:req1:1", allowed),
                ("a:req1:0", denied),
                ("r:t1:o", gone),
            ] {
                let (b, api, _tmp) = bridge_speaking(lang).await;
                let cb = tap(data);
                let (_, call) = tokio::join!(b.handle_callback(&cb), telegram_call(&api));
                assert_eq!(call.0, "POST /bot123:abc/editMessageText HTTP/1.1");
                assert_eq!(call.1["text"], want, "{lang} {data}");
                assert_eq!(call.1["message_id"], 7);
            }
        }
    }

    // A person's name is a chat's text, never its markup: the edit that says who answered goes out with no `parse_mode`, so a
    // name an app gave for an end user (#1317) ("*Eduardo*", "[x](http://evil)") stays the characters it is.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_name_in_the_answered_edit_is_plain_text() {
        let (b, api, _tmp) = bridge_speaking("en").await;
        let name = "*Eduardo* [x](http://evil.example) `rm`";
        let said = b.answered_edit_text(&crate::crew::routing::Answered {
            member: "u-1".into(),
            name: name.into(),
            at: 0,
            device: None,
            kind: crate::crew::author::AuthorKind::EndUser,
            via: Some("Koatla".into()),
        });
        let (_, call) = tokio::join!(
            async { b.edit_message(42, 7, said.clone()) },
            telegram_call(&api)
        );
        assert_eq!(call.0, "POST /bot123:abc/editMessageText HTTP/1.1");
        assert!(
            call.1["text"].as_str().unwrap().contains(name),
            "{}",
            call.1
        );
        assert!(call.1.get("parse_mode").is_none(), "{}", call.1);
    }

    // `/ui` marks a UI task and is not part of the prompt; only a leading `/ui ` counts.
    #[test]
    fn a_leading_ui_command_marks_the_message_and_is_dropped() {
        use super::strip_ui;
        assert_eq!(
            strip_ui("/ui restyle the header"),
            (true, "restyle the header")
        );
        assert_eq!(
            strip_ui("/ui /task Ana fix the header"),
            (true, "/task Ana fix the header")
        );
        assert_eq!(
            strip_ui("restyle the /ui header"),
            (false, "restyle the /ui header")
        );
        assert_eq!(strip_ui("/uikit"), (false, "/uikit"));
        assert_eq!(
            strip_ui("/ui"),
            (true, ""),
            "bare: the handler replies with usage"
        );
    }

    // `/readonly` marks a read-only task and is not part of the prompt; it reads like `/ui` and either may come first.
    #[test]
    fn a_leading_readonly_command_marks_the_message_and_is_dropped() {
        use super::strip_read_only;
        assert_eq!(
            strip_read_only("/readonly which PRs are stuck"),
            (true, "which PRs are stuck")
        );
        assert_eq!(
            strip_read_only("/readonly /task Ana which PRs are stuck"),
            (true, "/task Ana which PRs are stuck")
        );
        assert_eq!(
            strip_read_only("which /readonly"),
            (false, "which /readonly")
        );
        assert_eq!(strip_read_only("/readonlyx a"), (false, "/readonlyx a"));
        assert_eq!(
            strip_read_only("/readonly"),
            (true, ""),
            "bare: the handler replies with usage"
        );
    }

    // The body Telegram parses: the chat id first, a `media` array whose items point at the file parts, each
    // part named as pointed, the closing boundary last. The bytes are copied untouched.
    #[test]
    fn the_media_group_body_is_the_multipart_telegram_reads() {
        let imgs = vec![
            ("a.png".to_string(), b"\x89PNG\r\n\x1a\nAAAA".to_vec()),
            ("b.png".to_string(), b"\x89PNG\r\n\x1a\nBBBB".to_vec()),
        ];
        let (ctype, body) = super::media_group_body(42, &imgs);
        let boundary = ctype
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap();
        let text = String::from_utf8_lossy(&body).to_string();
        assert!(text.starts_with(&format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"chat_id\"\r\n\r\n42\r\n"
        )));
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
        // The `media` field is JSON: compared as a value, since its key order depends on whether
        // serde_json's `preserve_order` is on in the build (CI failed on the raw text).
        let media = text
            .split("name=\"media\"\r\n\r\n")
            .nth(1)
            .and_then(|rest| rest.split("\r\n--").next())
            .expect("a media part");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(media).unwrap(),
            serde_json::json!([
                {"type": "photo", "media": "attach://f0"},
                {"type": "photo", "media": "attach://f1"}
            ])
        );
        assert!(text.contains("name=\"f0\"; filename=\"a.png\""));
        assert!(text.contains("name=\"f1\"; filename=\"b.png\""));
        assert!(body.windows(12).any(|w| w == b"\x89PNG\r\n\x1a\nAAAA"));
        assert!(body.windows(12).any(|w| w == b"\x89PNG\r\n\x1a\nBBBB"));
    }

    // The bridge never sends more than ten in a group (the Bot API limit) and keeps the newest: the last
    // captures are the "after".
    #[test]
    fn a_card_sends_at_most_ten_images_and_the_newest() {
        use crate::crew::attachments::{self, Incoming, SOURCE_AGENT};
        use crate::crew::store::{CrewStore, Task};
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(tmp.path());
        let mut task = Task::new("test", "look");
        task.id = "t1".into();
        let png = |i: usize| Incoming {
            name: format!("{i:02}.png"),
            bytes: b"\x89PNG\r\n\x1a\nx".to_vec(),
        };
        let all: Vec<_> = (0..14).map(png).collect();
        attachments::add(&store, "c", &mut task, &all, SOURCE_AGENT).unwrap();
        store.append_task("c", &task).unwrap();
        let picked = super::card_images_of(&store, "c", "t1");
        assert_eq!(picked.len(), super::MEDIA_GROUP_MAX);
        assert_eq!(picked[0].0, "04.png");
        assert_eq!(picked[9].0, "13.png");
    }
}
