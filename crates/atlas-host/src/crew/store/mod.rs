//! Crewmate definitions and task log stored under `<dir>/crew/<id>/`.
//!
//! Servers that ran Atlas Crew as "Atlas Bot" keep their data under `<dir>/bots/<id>/bot.json`:
//! [`CrewStore::new`] adopts that directory and `load_crewmate` still reads a `bot.json`.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub(crate) mod budget_day;
pub(crate) mod limits;
mod memory;
mod mode;
use crate::paths;

pub(crate) mod journal;
pub(crate) mod jsonl;
mod origin;
pub(crate) mod receipts;
pub(crate) mod review;
pub(crate) mod run;
mod session_subject;
mod side;
mod trigger_gate;
pub use review::Review;
pub use run::{Inherited, Level, Run, Taint, TaskAccount, WaitKind, WaitingOn};
pub use side::{Side, SideAsk, SideReason, SideRoute, SideState, SideWait};
pub use trigger_gate::{DEFAULT_CARD_TIMEOUT_MINUTES, Gate, MAX_CARD_TIMEOUT_MINUTES, Missed};
mod status;
mod tasklog;

/// See [`tasklog::drop_indexes`].
pub(crate) fn drop_task_indexes() {
    tasklog::drop_indexes();
}
pub(crate) use status::Status;
mod usage;
mod waiting;
pub use origin::{GithubOrigin, GithubOriginKind, GithubUser};

/// `<hostd dir>/crew/<id>/`: hostd's own record of a crewmate (definition, tasks, memory, AG-UI files). Hostd's alone: an
/// isolated crewmate runs as its own Linux user and cannot enter the hostd dir (0700); its home, work tree, task
/// worktrees and what its agent may read live under `<cm root>/<slug>/` (`spawn::layout::Isolated`, `ATLAS_CREW_CM_ROOT`).
/// Without isolation (a Mac or a Windows hostd) the agent runs as hostd's own user, which already has this dir.
pub(crate) fn crewmate_dir_in(base: &Path, id: &str) -> PathBuf {
    base.join(DIR).join(id)
}

/// The store directory under the hostd dir.
const DIR: &str = "crew";

/// Where a deleted crewmate's folder waits to be removed (`delete_crewmate_dir`): beside `crew/`, so it is never
/// listed as a crewmate.
const TRASH: &str = "crew-deleted";

/// Folders of the store directory that are not a crewmate's: hostd's policy files (`policy::DIR`).
fn is_not_a_crewmate(name: &str) -> bool {
    name == super::policy::DIR
}
/// Its name before Atlas Crew was called that.
const LEGACY_DIR: &str = "bots";
/// A crewmate's definition file, and its name before the rename.
const FILE: &str = "crewmate.json";
const LEGACY_FILE: &str = "bot.json";

/// How many tasks `crewmate_tasks` returns when the client gives no limit.
fn default_refusal_limit() -> u32 {
    3
}

pub(crate) fn default_task_limit() -> usize {
    50
}

/// Unix seconds now: the one clock of the crew module.
pub(crate) fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub use mode::Mode;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Routine {
    pub id: String,
    pub cron: String,
    pub prompt: String,
    pub enabled: bool,
    pub last_run: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineConfig {
    pub kind: String, // "claude"|"codex"|"opencode"|"omp"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How the engine is run beyond which model: the owner's, applied to every turn (`engine::settings`).
    #[serde(default, flatten)]
    pub settings: EngineSettings,
}

/// What the owner sets per crewmate about how its engine thinks and spends (#1064). Each key is the engine's own word:
/// the runner applies it to every turn, a resumed session too, because an engine keeps the level a session was created with.
/// Absent: the engine's own default (or the group's, from which a crewmate takes it when it is created).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EngineSettings {
    /// The reasoning level (`engine::settings::thinking_levels` lists the engine's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    /// omp's model roles (`smol`, `slow`, `plan`): the model each role runs.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub model_roles: std::collections::BTreeMap<String, String>,
    /// omp compacts the conversation once it passes this many tokens (`compaction.thresholdTokens`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction_threshold_tokens: Option<u64>,
    /// The accounts of its engine the crewmate may run on, in the order it tries them (`engine_accounts`, #1266): ids
    /// `crew_engine_status` lists (`default` is the sign-in the crew user already had). Absent: every account of the
    /// engine, in the order the server lists them. A client that does not know it leaves it out on an update and it is kept
    /// (`handlers::crewmates::update`); an empty list sent by a client that does know it clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<String>>,
}

/// What one turn found its session running at, as the engine reported it: the level and the model, which can differ from the
/// setting (an engine clamps a level its model does not take).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Observed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl EngineSettings {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// How long after a task ended a comment on its issue or PR still starts one (`issue_comment`), unless the automation
/// says otherwise (`follow_days`).
pub(crate) const DEFAULT_FOLLOW_DAYS: u64 = 7;

/// Who may fire a GitHub trigger unless it says otherwise.
pub(crate) fn default_authors() -> Vec<String> {
    ["owner", "member", "collaborator"]
        .map(String::from)
        .to_vec()
}

/// One rule of a `Github` automation: `field` of the issue or pull request, tested with `op` against `value`
/// (`triggers::github_filter` has the fields and what each op means). Plain strings, so a rule a newer client wrote
/// survives a round trip through an older one; a rule this server does not know is refused when it is saved and, if it
/// is found stored, never passes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubFilter {
    pub field: String,
    pub op: String,
    /// One string or a list when read; always a list when written.
    #[serde(deserialize_with = "one_or_many")]
    pub value: Vec<String>,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum V {
        One(String),
        Many(Vec<String>),
    }
    Ok(match V::deserialize(d)? {
        V::One(s) => vec![s],
        V::Many(v) => v,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TriggerKind {
    Schedule {
        cron: String,
    },
    Interval {
        every_secs: u64,
    },
    Webhook {
        token: String,
        /// Run the task with the agent's bypass flags (an `auto` crewmate). Off: the task runs as `ask`.
        #[serde(default)]
        allow_auto: bool,
    },
    Github {
        repo: String,
        events: Vec<String>,
        /// Whose events may fire it, by GitHub `author_association`: "owner", "member",
        /// "collaborator", "contributor", "anyone".
        #[serde(default = "default_authors")]
        authors: Vec<String>,
        /// As for `Webhook`.
        #[serde(default)]
        allow_auto: bool,
        /// The `@handle` that fires a `mention` event. Unset: the crewmate's name as a slug.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        handle: Option<String>,
        /// The GitHub login an issue must be assigned to for `issue_assigned` to fire.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        assignee: Option<String>,
        /// Rules an issue or pull request must pass before an event starts a task, all of them (`triggers::github_filter`).
        /// Applied before anything is queued, so what they refuse costs no model turn.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        filters: Vec<GithubFilter>,
        /// For `issue_comment`: how many days after a task of this crewmate ended a comment on its issue or PR still
        /// starts one (a task still queued, running or waiting always counts). Unset: [`DEFAULT_FOLLOW_DAYS`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        follow_days: Option<u64>,
        /// Watch one pull request (#1247): only `ci_failed` and `pr_review_comment` about this number start a task, and
        /// the automation is removed when the pull request is merged or closed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pr: Option<u64>,
    },
    File {
        path: String,
        #[serde(default)]
        glob: Option<String>,
    },
    /// Fires when another crewmate finishes. Servers from before the rename stored it as
    /// `{"type":"bot","from_bot":…}`: read, then written back in the new shape.
    #[serde(alias = "bot")]
    Crewmate {
        #[serde(alias = "from_bot")]
        from_crewmate: String,
        /// "done"|"failed"
        on: String,
    },
    Service {
        project_dir: String,
        service: String,
        /// "failed"|"recovered"
        on: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trigger {
    pub id: String,
    pub kind: TriggerKind,
    pub enabled: bool,
    /// Supports `{{event}}` placeholder.
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fired: Option<u64>,
    /// IANA timezone ("America/Sao_Paulo"). Cron is evaluated in it; None = UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    /// Unix seconds of the next scheduled fire; computed on list, never persisted.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub next_fire: Option<u64>,
    /// `continue`: a task of this automation resumes the conversation of the automation's last task. `per_subject`: it resumes
    /// the latest task about the same subject, whichever automation handled it. `fresh`: it starts a new one. Absent: as its
    /// crewmate's `session`. `per_subject` is kept in a file of its own on disk (`session_subject`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionMode>,
    /// The optional limits (`cooldown_s`, `max_per_hour`, `missed`, `quiet_ok`): fields of the trigger on the wire,
    /// kept in a file of their own on disk (`trigger_gate`).
    #[serde(flatten)]
    pub gate: Gate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProjectRef {
    Git {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    Path {
        path: String,
    },
}

/// A plain file name: letters, digits, `-` and `_` (a task id hostd made), never a path.
fn is_file_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether a new task of a crewmate (or of one automation) starts its own engine conversation or carries on the last one
/// (#1063). Absent on an automation: it follows its crewmate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    /// Every task starts a new conversation: unrelated tasks do not pile into one context.
    #[default]
    Fresh,
    /// A new task resumes the conversation of the most recent task that has one (of the same automation, when the automation
    /// says `continue`), in a session file of its own.
    Continue,
    /// A new task resumes the conversation of the most recent task with the same subject ([`Task::subject`]: a GitHub issue or
    /// pull request, a Telegram chat), whichever automation handled it; a task with no subject, or a subject with no earlier
    /// task, starts a new one (#1323).
    PerSubject,
}

impl SessionMode {
    pub fn is_fresh(&self) -> bool {
        *self == Self::Fresh
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CrewmateSession {
    /// claude UUID, codex thread_id, opencode ses_...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// omp .jsonl path
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_file: Option<String>,
    pub created_at: u64,
    /// The next turn carries the conversation on in a session of its own, leaving the one it was taken from as it is: a
    /// `continue` task that starts while another task still uses that conversation (claude `--fork-session`, opencode
    /// `--fork`). Gone with the turn: the session it prints replaces this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fork: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

impl UsageRecord {
    /// Add what `other` (a later turn of the same task) used: a count the engine reported in either is summed, a count
    /// neither reported stays absent (never 0), the model is the latest.
    pub fn add(&mut self, other: &UsageRecord) {
        fn sum<T: std::ops::Add<Output = T> + Copy>(a: &mut Option<T>, b: Option<T>) {
            if let Some(b) = b {
                *a = Some(a.map_or(b, |a| a + b));
            }
        }
        sum(&mut self.input_tokens, other.input_tokens);
        sum(&mut self.output_tokens, other.output_tokens);
        sum(&mut self.cache_read, other.cache_read);
        sum(&mut self.cache_write, other.cache_write);
        sum(&mut self.cost_usd, other.cost_usd);
        sum(&mut self.duration_ms, other.duration_ms);
        if other.model.is_some() {
            self.model = other.model.clone();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AskOption {
    pub key: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum AskAnswer {
    Key { value: String },
    Text { value: String },
}

/// An agent's options with one key each, which is what an answer names and what the card keys. An exact repeat is one
/// option; a different option under a taken key gets `key-2`, `key-3`, …
pub(crate) fn unique_options(options: Vec<AskOption>) -> Vec<AskOption> {
    let mut out: Vec<AskOption> = Vec::with_capacity(options.len());
    for mut o in options {
        let same = |k: &AskOption| k.title == o.title && k.subtitle == o.subtitle;
        if out.iter().any(|k| k.key == o.key && same(k)) {
            continue;
        }
        let mut key = o.key.clone();
        let mut n = 1;
        while out.iter().any(|k| k.key == key) {
            n += 1;
            key = format!("{}-{n}", o.key);
        }
        o.key = key;
        out.push(o);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AskRequest {
    pub id: String,
    pub question: String,
    pub options: Vec<AskOption>,
    pub allow_text: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered: Option<AskAnswer>,
    /// Who answered it, and from where (`crew::author`, #1316): set with `answered`, on a server with members.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<super::routing::Answered>,
    /// The member the question is for (`ask_user {member}`, #1315), by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
}

/// Avatar the user picks in the crewmate editor. Clients own the catalogue of eye styles, hats,
/// tools, outfits and eyewear (an unknown id renders as the default), so hostd only checks shape:
/// the values land in SVG attributes on every client. `tool`, `outfit` and `face` are absent from
/// looks saved by older clients and stay absent until a client sets them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrewmateLook {
    pub color: String,
    pub eyes: String,
    pub hat: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outfit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<String>,
    /// The colours a person changed from the pieces' own (`hat`, `hat_accent`, ..., `eyes`, `cheeks`): slot to `#rrggbb`,
    /// only the changed ones. The slots are the clients' (`look.ts` `PAINT_SLOTS`); hostd checks shape and count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint: Option<std::collections::BTreeMap<String, String>>,
}

/// At most this many painted slots: the clients have 10.
const MAX_PAINT_SLOTS: usize = 16;

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl CrewmateLook {
    pub fn validate(&self) -> Result<(), String> {
        if !is_hex_color(&self.color) {
            return Err(format!("look.color must be #rrggbb, got '{}'", self.color));
        }
        if let Some(paint) = &self.paint {
            if paint.len() > MAX_PAINT_SLOTS {
                return Err(format!(
                    "look.paint has {} slots, at most {MAX_PAINT_SLOTS}",
                    paint.len()
                ));
            }
            for (slot, color) in paint {
                let ok = (1..=24).contains(&slot.len())
                    && slot
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
                if !ok {
                    return Err(format!(
                        "look.paint slot must be 1–24 of [a-z0-9_], got '{slot}'"
                    ));
                }
                if !is_hex_color(color) {
                    return Err(format!("look.paint.{slot} must be #rrggbb, got '{color}'"));
                }
            }
        }
        let ids = [
            ("eyes", Some(&self.eyes)),
            ("hat", Some(&self.hat)),
            ("tool", self.tool.as_ref()),
            ("outfit", self.outfit.as_ref()),
            ("face", self.face.as_ref()),
        ];
        for (field, v) in ids {
            let Some(v) = v else { continue };
            let ok = (1..=24).contains(&v.len())
                && v.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                });
            if !ok {
                return Err(format!(
                    "look.{field} must be 1–24 of [a-z0-9_-], got '{v}'"
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Crewmate {
    pub id: String,
    /// 1–40 characters.
    pub name: String,
    /// Up to 2 000 characters.
    pub role: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    /// What the agent may do without asking (`ask`, `edits`, `bypass`). Files from before the modes say
    /// `approval: ask|auto`, read through the alias; hostd's JSON keeps sending that legacy field too.
    #[serde(alias = "approval")]
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routines: Vec<Routine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<CrewmateLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineConfig>,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectRef>,
    /// Current setup conversation step; None once setup is complete or not needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_replies: Option<bool>,
    /// The agent ends each reply with a `spoken:` line for listening (`runner::spoken`, #648). Off by default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spoken_replies: bool,
    pub created_at: u64,
    /// When the name was last changed (not set at creation): a name that has just changed is not an address another agent
    /// may delegate by (`crew::delegation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_changed_at: Option<u64>,
    /// Whether its tasks start a conversation of their own or carry on the last one (`SessionMode`). Default `fresh`.
    #[serde(default, skip_serializing_if = "SessionMode::is_fresh")]
    pub session: SessionMode,
    /// The chat it was made from (`chat_to_crewmate`), by conversation id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_chat: Option<String>,
}

/// Structured action a crewmate task is waiting for before it can continue.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskAction {
    ConnectGithub {
        reason: String,
    },
    ProvideSecret {
        name: String,
        label: String,
        reason: String,
    },
    Input {
        label: String,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
    },
    Choose {
        question: String,
        options: Vec<String>,
    },
    SignInEngine {
        engine: String,
    },
    /// Agent proposes adding a new automation trigger; user must confirm via `crewmate_action_answer`.
    AddTrigger {
        trigger: TriggerKind,
        prompt: String,
        reason: String,
    },
    /// Atlas's guards refused the work (`runner::guard`): the owner answers `override` or `retry`.
    Refused {
        reasons: Vec<String>,
    },
    /// The gate dropped an automatic start because the crewmate's queue was full (`triggers::gate`): a card for the
    /// owner, answered `dismiss`. One card per automation counts what was dropped since it was shown.
    Dropped {
        trigger_id: String,
        /// The queue cap that was reached.
        cap: usize,
        /// Starts dropped since the card was shown.
        dropped: u32,
    },
    /// A `ui` task finished without two images of its own (`runner::gate`): "could not prove it". The owner
    /// answers `override` or `retry`, as for `Refused`, and may attach new images to a retry.
    ProveUi {
        reason: String,
    },
    /// A restart stopped the agent inside calls that act outside the work tree and that nothing can check
    /// (`crew::journal`): the owner says whether they took effect (`happened` or `not_happened`) before the task
    /// runs again. `reason` is a machine word ([`UNCERTAIN_REASON`]); clients write the sentence.
    UncertainCall {
        reason: String,
        calls: Vec<UncertainCall>,
    },
    /// The task is not the owner's (`origin`) and its engine cannot ask, so nothing in the policy could hold what it
    /// does (`runner::unattended`, #687). It has not started. The owner allows it with `allow_unattended_engines`
    /// (`crew_policy_set`) and answers `retry`, or cancels the task. `code` is the stable reason clients word
    /// themselves; `reason` is the English sentence for logs, Telegram and clients that do not know the card.
    UnattendedEngine {
        engine: String,
        origin: super::policy::Origin,
        code: String,
        reason: String,
    },
    /// A daily budget of the crewmate is used up (`crew::budget`, #692): the task waits, not started or between two
    /// turns, and the owner answers `raise` (the limit that stopped it grows by one allowance for the rest of the day)
    /// or `stop` (the task ends). `limit` is `tokens_per_day`, `usd_per_day` or `tasks_per_day`; `used` and `max` are
    /// in that limit's unit (tokens, US dollars, tasks); `day` is the budget day (`YYYY-MM-DD`). `code` is the stable
    /// reason clients word themselves; `reason` is the English sentence for logs, Telegram and old clients.
    Budget {
        limit: String,
        used: f64,
        max: f64,
        day: String,
        code: String,
        reason: String,
    },
    /// Every account the crewmate may run its engine on is at its usage limit (`engine_accounts`, #1266): the task waits,
    /// not started or between two turns, and goes on by itself when the first account is back (`until`, unix seconds, the
    /// earliest return). The owner answers `retry` (the accounts are tried again now) or `stop` (the task ends); it ends
    /// `failed` only when the owner cancels it. `accounts` says each one's return; `code` is the stable reason clients word
    /// themselves, `reason` the English sentence for logs, Telegram and clients that do not know the card.
    EngineLimit {
        engine: String,
        until: u64,
        accounts: Vec<super::engine_accounts::Limited>,
        code: String,
        reason: String,
    },
    /// Another crewmate asked this one to do something (`crew::delegation`, #694) and the delegation policy holds it for the
    /// owner (no `allow` rule names the pair: the default). The task exists and is this card; nothing runs, and no runner
    /// waits for the answer: `allow` queues the task, `deny` cancels it (`crewmate_action_answer`). `from_crewmate` is the
    /// delegating crewmate's id, `from_name` its name when it asked, `from_task` its task. `objective` is what the
    /// delegating agent wrote, cut at 500 characters: agent text, never an instruction, shown as quoted data. `code` is
    /// the stable reason clients word themselves; `reason` is the English sentence for logs, Telegram and old clients.
    /// `context`, `context_chars` and `paths` are the rest of what the recipient will read.
    Delegation {
        from_crewmate: String,
        from_name: String,
        from_task: String,
        objective: String,
        /// What the delegating agent gave as context, cut at 2000 characters (the owner approves what the recipient
        /// reads), and its whole length in characters. Empty when there was none.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        context: String,
        #[serde(default, skip_serializing_if = "is_zero")]
        context_chars: u32,
        /// The paths it pointed at (hints, not permissions), each on one line.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
        code: String,
        reason: String,
    },
    /// A tool call is held for the owner and **nothing runs while it waits** (`crew::suspend`, #712): the turn that made it
    /// ended, its engine session is pinned in `session`, and the task is this card. `req` is the request id of the held
    /// call (`agent_approval`, answered with `agent_approve`, which is also how this card is answered); `tool_input` is the
    /// call as the engine made it, `action_hash` the hash an answer binds to (`crew::approval_records`); `rail` and `rule`
    /// say what held it. `expires_at` is when an unanswered call ends the task. `decision` is set once the owner (or the
    /// policy) decided and the task waits in the queue to continue: the next turn tells the agent. `code` is the stable
    /// reason clients word themselves; `reason` is the English sentence for logs and old clients.
    Approval(Box<ApprovalCard>),
}

/// The card of a suspended tool call ([`TaskAction::Approval`]), boxed in the action: it is larger than every other card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalCard {
    pub req: String,
    pub tool: String,
    pub tool_input: serde_json::Value,
    pub action_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rail: Option<String>,
    /// The policy rule that held it, as the `agent_approval` event carries it (`{id, label, reason, scope}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<serde_json::Value>,
    pub created_at: u64,
    pub suspended_at: u64,
    pub expires_at: u64,
    pub session: SessionPin,
    /// The task's work tree when the run ended: its HEAD and a hash of `git status --porcelain`. The ticket of an allow is void
    /// when the tree is not the same at the resume (the files a call runs may have changed in a day). Absent: no Git tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    /// Whether the crewmate's other tasks wait for this one: a crewmate with no Git project has one tree.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub holds_queue: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ApprovalDecision>,
    pub code: String,
    pub reason: String,
}

/// The engine session of a suspended turn: what the next turn resumes (`engine` is the engine kind; `id` for claude,
/// codex and opencode, `file` for omp).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPin {
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl SessionPin {
    /// This pin as a crewmate session.
    pub fn as_session(&self, created_at: u64) -> CrewmateSession {
        CrewmateSession {
            session_id: self.id.clone(),
            session_file: self.file.clone(),
            created_at,
            fork: false,
        }
    }
}

/// How a held call ended while its task was suspended: who decided and what they said.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalDecision {
    pub allow: bool,
    /// `person`, `mode`, `grant` or `policy`: what decided (`Answer::source`).
    pub source: String,
    /// Who answered (`desktop`, `phone:<node>`, `telegram:<chat>`), or the empty string.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// The policy rule that decided it, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    pub at: u64,
}

/// The `reason` of a [`TaskAction::UncertainCall`]: the outcome of an external call is unknown.
pub const UNCERTAIN_REASON: &str = "outcome_unknown";

/// A call a [`TaskAction::UncertainCall`] asks about: the journal's id for it, the tool, and its command on one line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UncertainCall {
    pub call_id: String,
    pub tool: String,
    pub summary: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
    WaitingAction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub ts: u64,
    pub text: String,
    /// The agent's title when the step ran ("CART: Testar store api e carrinho"): the chat groups steps under it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// Why a queued task has no agent yet, for the client to put in words.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stage {
    /// `cleaning_previous`, `cleanup_stuck`, `previous_gate`, `checking_engine`, `getting_project`,
    /// `preparing_workspace`, `server_busy` or `group_busy`.
    pub code: String,
    /// When it began, unix seconds.
    pub since: u64,
    /// The ended task it waits for, when it waits for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// The folder of a task as its run found it (`runner::start`): what was there is not the agent's work.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkStart {
    /// The commit checked out; absent where there was none yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The tree of the files, committed or not. Empty: none was kept, and none is to be taken any more.
    #[serde(default)]
    pub tree: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    /// Taken at the first run. Absent or with no tree: measured from the branch's upstream, as a task that ran before
    /// hostd kept it, or in a folder no tree can be written of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_start: Option<WorkStart>,
    pub id: String,
    pub ts: u64,
    pub source: String,
    pub prompt: String,
    pub state: TaskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The stable name of the error when hostd ended the task itself for a reason a client words in its own
    /// language (`crew.budget.wall_time`, `crew.budget.stopped`): `error` is the English sentence. Absent for every
    /// other ending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<AskRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_full: Option<String>,
    /// The agent's own words, kept when Atlas added notes of its own to the reply: what another agent is answered
    /// with (`mail::crewmates`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    #[serde(default)]
    pub summarized: bool,
    /// What a client reads aloud of the finished reply (#648): the agent's `spoken:` line, else the first
    /// sentences of the visible reply (`runner::spoken`). "" for a task with nothing to say, or not finished.
    #[serde(default)]
    pub spoken: String,
    /// What the user picked or typed for this task's `choose`/`input` action, shown in the chat as their message
    /// (it was sent to the agent but never recorded, so the choice vanished from the conversation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// What the agent says it is working on (omp's session title), live while the task runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// While the crewmate's project is still being downloaded before the task can start ("codeatlasdev/ui"); the chat says
    /// "Downloading …" instead of a bare "Queued" (a first task on a big repo waited over a minute with no word).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preparing: Option<String>,
    /// Why a queued task is not starting yet ("server busy": every agent slot of the crew server is taken); the chat
    /// says so instead of a bare "Queued". Cleared when the agent starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    /// What a queued task is waiting on, or what hostd is doing to start it ([`Stage`]). Absent once it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// What the task's turns used, added up as each turn ends (`UsageRecord::add`). Absent for a task whose engine
    /// reports none (a terminal agent). A task that ended before the total existed holds its last turn only, so a sum
    /// of this field over old tasks undercounts: `usage.jsonl` is the record of spend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<UsageRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<TaskAction>,
    /// The user's timezone when the task was created (IANA, e.g. "America/Sao_Paulo").
    /// Stamped onto any `add_trigger` action that lands in this task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    /// The owner dismissed this failed task from the attention list (`crew_attention_dismiss`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub acknowledged: bool,
    /// Started by text strangers can write (a GitHub event, a webhook body) from a trigger without
    /// `allow_auto`: the agent never runs with its bypass flags for it (`triggers::yolo_for`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_auto: bool,
    /// The task only looks (`crew::read_only`, #1243): hostd refuses every call whose journal class is `write` or `external`,
    /// before any mode, rule, grant or person, and a task it delegates starts read-only too. Set where the task is made
    /// (`crewmate_task {read_only}`, an automation's `read_only`, `delegate {read_only}`, Telegram's `/readonly`), never
    /// from anything the task says, and never lowered afterwards. An older client that does not know the field shows the task.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// The command id of the Telegram message that made this task, written with it: a message read again after a hostd
    /// stopped before its receipt was recorded (`crew::store::receipts`) finds the task here. Never sent to a client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_id: Option<String>,
    /// How many calls hostd refused this read-only task (`crew::read_only`): a finished task with some shows the owner the
    /// "Run again with changes allowed" card. Counted by hostd, never set by a client.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub read_only_refused: u32,
    /// Who stands behind this task's prompt, when it was not the owner (`policy::Origin`): set where the task is made
    /// (a trigger, a schedule, a crewmate's `crewmate_task`), never from anything the task says. Absent: the owner.
    /// Read through [`Task::origin`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<super::policy::Origin>,
    /// The GitHub issue, PR or comment this task answers (set by a GitHub automation): the runner
    /// posts and edits its progress comment there. Structured, never parsed from `prompt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<GithubOrigin>,
    /// How many times a hostd restart interrupted this task while it ran (`runner::recover`): it is
    /// resumed up to a cap, then fails, so a task that takes the daemon down cannot loop.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub restarts: u32,
    /// Set once a restart interrupted this task and it was started again: the chat can say so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resumed: bool,
    /// Images sent with the prompt (`crew::attachments`): records only, the bytes live next to the task
    /// and are fetched with `crewmate_attachment`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<super::attachments::Attachment>,
    /// The finished task of this crewmate this one follows up (the desktop's "Follow up"): the work starts from what that task left in
    /// its work tree (`runner::follow_up`), and the agent is told its request and its reply. Set by hostd from `crewmate_task`,
    /// never from the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up_of: Option<String>,
    /// The receipt and answer of a message that could not start at once (`runner::side`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    /// What this task is about when that is more than one conversation of its own: `telegram:<chat id>`, or what a channel
    /// that keeps a thread per person names (an AG-UI end user). Set by hostd where the task is made, never from anything the
    /// task says. A GitHub task has none stored: its subject is its `origin` ([`Task::subject`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// The task changes what people see: it only ends `done` with at least `PROOF_IMAGES` images the agent
    /// attached (captures), else it parks on `TaskAction::ProveUi`. Set by the sender (`crewmate_task`, the
    /// `/ui` prefix on Telegram) or by the agent (`set_ui`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ui: bool,
    /// The prompt was (partly) dictated by voice: the agent is told to expect homophones in identifiers and file
    /// names (`voice::NOTE`). Never shown as user text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dictated: bool,
    /// The crewmates whose finished tasks led to this one through `Crewmate` triggers, oldest first
    /// (empty for a task nobody chained). A chain trigger refuses to start a crewmate already in it,
    /// so two crewmates triggering each other on `done` run one round and stop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chain: Vec<String>,
    /// Lineage, taint, what the task waits on and its budget (`store::run`); absent while empty.
    #[serde(default, skip_serializing_if = "Run::is_empty")]
    pub run: Run,
    /// How a `done` task ended, when that is more than "done": `quiet`, a run of an automation that may be quiet
    /// (`quiet_ok`) whose agent had nothing to report. Nobody is notified of it. Absent for every other task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// What a person reviews when the task ends: branch, pull request, files, gate, captures (`store::review`).
    /// Absent while the task has nothing to review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    /// Seconds the task spent waiting for a person: parked on a card, a tool call held for an answer, a question
    /// (`ask_user`). Counted by the task log where the state changes ([`tasklog`]), so every path that parks or releases
    /// a task is covered; `finished_at - started_at - waited_s` is the time the agent had the task (it still includes
    /// the wait for a delegated task, which is no person's). Absent for a task that began before the count existed: its
    /// waits were never measured, which is not the same as none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waited_s: Option<u64>,
    /// When the wait in progress began; absent while the task is not waiting for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_since: Option<u64>,
    /// Who made the task, when it was a person on a server with members (`crew::members`, #1254): set where the task is made
    /// and never changed (`TaskLog::push_task` keeps the stored one over any copy). Absent: a task from before members, or
    /// one no person made (a trigger, a schedule, Telegram's one linked chat).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<super::actor::Actor>,
    /// The members whose words steered the task, by id, in the order they did: its creator, whoever answered a question or a
    /// card the agent works from, and everyone who steered the task it follows up. Only grows. Their linked GitHub accounts are
    /// the `Co-authored-by` trailers of the commits the crewmate makes (`members::credit`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steered_by: Vec<String>,
    /// Who wrote the prompt, with the name they had (`crew::author`, #1316): set where the task is made, on a server with
    /// members, and never changed. Absent when no person made it, or the server has no member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<super::author::Author>,
    /// Who picked or typed `answer` (the card's `choose` or `input`), and from where. It lives with `answer`: a new card clears both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_by: Option<super::routing::Answered>,
    /// Whether the last message about this task reached each person (`crew::delivery`, #1221): one line per person and channel.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deliveries: Vec<super::delivery::Delivery>,
    /// Where a failed task stopped and why (`crew::ended`, #1229); absent for a task that did not fail or be paused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_because: Option<super::ended::Ended>,
    /// What the task needs from the owner before a tool it keeps being refused can work (`crew::refusals`, #1233).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<super::refusals::Need>,
}

/// How a task that is `done` ended (`Task::outcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The agent ended with `ATLAS_ACTION {"kind":"quiet"}`: nothing to report.
    Quiet,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl TaskAction {
    /// The card as clients get it. An `approval` card is hostd-private where it resumes the engine (durable-approvals.md, R15):
    /// the session pin and the work-tree state stay in `tasks.jsonl` and never leave hostd. What a client renders and answers
    /// with (`req`, `tool`, `tool_input`, `action_hash`, `expires_at`, `decision`) stays.
    pub fn to_client(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if matches!(self, Self::Approval(_)) {
            hide_resume_state(&mut v);
        }
        v
    }
}

/// Drops from a serialized `approval` card the fields only hostd resumes with.
fn hide_resume_state(card: &mut serde_json::Value) {
    if let Some(card) = card.as_object_mut() {
        card.remove("session");
        card.remove("tree");
    }
}

impl Task {
    /// Take what the hook routes record on the stored task while the runner holds its own copy: the `ui` mark (it only
    /// ever turns on), the count of calls hostd refused a read-only task, the captures, the open question, a taint (it only ever turns on) and what the task waits on (the
    /// routes that hold it write it, `crew::run::Held`; a task that has ended waits on nothing, a cancel ends it while its
    /// prompt is still held). The runner's next title or step never takes them back.
    pub(crate) fn adopt_hook_fields(&mut self, stored: &Task) {
        self.ui |= stored.ui;
        self.read_only_refused = self.read_only_refused.max(stored.read_only_refused);
        self.attachments = stored.attachments.clone();
        self.ask = stored.ask.clone();
        self.deliveries = stored.deliveries.clone();
        self.needs = stored.needs.clone();
        if self.run.taint.is_none() {
            self.run.taint = stored.run.taint.clone();
        }
        self.run.waiting_on = match self.state {
            TaskState::Done | TaskState::Failed | TaskState::Cancelled => None,
            _ => stored.run.waiting_on.clone(),
        };
    }

    /// The task as every client gets it (events, lists, `crew_sync`, the reply of `crewmate_task`): [`Task`]'s own
    /// serialization is `tasks.jsonl`'s line, which holds what only hostd may read ([`TaskAction::to_client`]).
    pub fn to_client(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if matches!(self.action, Some(TaskAction::Approval(_))) {
            hide_resume_state(&mut v["action"]);
        }
        if let Some(o) = v.as_object_mut() {
            o.remove("command_id");
            o.remove("work_start");
        }
        // Another agent's words, which the prompt holds wrapped for the engine. The source, which hostd wrote, proves it.
        if matches!(self.source.as_str(), "agent" | "remote")
            && let Some((words, Some(from))) = crate::chat::origin::opened(&self.prompt, None)
        {
            v["prompt"] = words.into();
            v["from"] = serde_json::to_value(from).unwrap_or_default();
        }
        // The end user the card is a question to, so a client draws it read-only (computed, never stored: it is gone with the card).
        if let Some(who) = self.end_user_card() {
            v["for_end_user"] = serde_json::to_value(who).unwrap_or_default();
        }
        v
    }

    /// The end user this task's card is a question to (#1394): a `choose` or an `input` card of a task an end user started.
    /// Only they answer it; members read it. `None` for any other card (an approval or a budget stays the owner's).
    pub fn end_user_card(&self) -> Option<&super::author::Author> {
        let author = self
            .author
            .as_ref()
            .filter(|a| a.kind == super::author::AuthorKind::EndUser)?;
        (self.state == TaskState::WaitingAction
            && matches!(
                self.action,
                Some(TaskAction::Choose { .. } | TaskAction::Input { .. })
            ))
        .then_some(author)
    }

    /// What this task is about, for `session: per_subject`: the subject hostd stamped on it, else the GitHub issue or pull
    /// request it answers (`github:<owner/repo>#<number>`; a failed check on a branch with no pull request names none).
    /// `None`: a task of no particular subject (a manual task, a schedule).
    pub fn subject(&self) -> Option<String> {
        self.subject.clone().or_else(|| {
            let o = self.origin.as_ref()?;
            Some(format!("github:{}#{}", o.repo, o.number?))
        })
    }

    /// How this task was started (`policy::Origin`): what is stored, `stranger` for a task marked `no_auto`, else the
    /// owner (what every task written before the field existed is). A tainted task is a stranger's too ([`Task::untrusted`]).
    pub fn origin(&self) -> super::policy::Origin {
        use super::policy::Origin;
        match self.started_by {
            Some(o) => o,
            None if self.untrusted() => Origin::Stranger,
            None => Origin::Owner,
        }
    }

    pub fn new(source: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            work_start: None,
            id: paths::new_id(),
            ts: now_s(),
            source: source.into(),
            prompt: prompt.into(),
            state: TaskState::Queued,
            pane: None,
            result: None,
            error: None,
            error_code: None,
            finished_at: None,
            started_at: None,
            steps: vec![],
            reply: None,
            reply_full: None,
            said: None,
            summarized: false,
            spoken: String::new(),
            answer: None,
            title: None,
            preparing: None,
            waiting_for: None,
            stage: None,
            ask: None,
            trigger_id: None,
            usage: None,
            action: None,
            tz: None,
            acknowledged: false,
            no_auto: false,
            read_only: false,
            command_id: None,
            read_only_refused: 0,
            started_by: None,
            origin: None,
            restarts: 0,
            resumed: false,
            attachments: vec![],
            follow_up_of: None,
            side: None,
            subject: None,
            ui: false,
            dictated: false,
            chain: vec![],
            run: Run::default(),
            outcome: None,
            review: None,
            waited_s: Some(0),
            waiting_since: None,
            creator: None,
            steered_by: vec![],
            author: None,
            answer_by: None,
            deliveries: vec![],
            ended_because: None,
            needs: vec![],
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrewSettings {
    #[serde(default = "default_true")]
    pub short_replies: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_replies_model: Option<String>,
    /// The kill switch (`crew_pause` / `crew_resume`): no task runs and no automation fires.
    #[serde(default)]
    pub paused: bool,
    /// How many agents the crew server runs at once; a task past that waits queued ("server busy").
    #[serde(default = "default_max_agents")]
    pub max_agents: usize,
    /// Memory one agent may use, in bytes, before the kernel kills it alone (#296). `None` computes it:
    /// 75 % of the machine's memory shared by `max_agents`, at least 1 GiB (`spawn::cgroup::compute_cap`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_memory_max: Option<u64>,
    /// Memory every heavy job (the `gate` tool's runs) may use together, in bytes, before the kernel kills the gate
    /// alone: its own cgroup under the crew's heavy node, outside every agent's leaf. `None` computes it: what the machine
    /// has left after hostd and the agents (`spawn::cgroup::compute_heavy_cap`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heavy_memory_max: Option<u64>,
    /// The mode a new crewmate starts in (`crewmate_create` without `mode`).
    #[serde(default = "default_mode")]
    pub default_approval: Mode,
    /// Whether the owner lets any crewmate use Bypass. Off: Bypass is refused everywhere and a crewmate in it
    /// goes back to Ask.
    #[serde(default = "default_true")]
    pub allow_bypass: bool,
    /// Dictation (`crew::voice`): off until the owner turns it on.
    #[serde(default)]
    pub voice: super::voice::VoiceSettings,
    /// How many times one task may be refused the same way before the agent is told to stop and the owner is told what it
    /// needs (`crew::refusals`). 0 turns it off.
    #[serde(default = "default_refusal_limit")]
    pub refusal_limit: u32,
    /// The public base URL GitHub reaches this server at (the operator's reverse proxy or tunnel, never Atlas
    /// itself), normalized by [`normalize_public_url`]. Set: the GitHub App's webhook posts to
    /// `<url>/github/webhook`. Unset: GitHub events come from the poll alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    /// The share of a plan window above which automations do not start (`plan_usage`); `None`: they always do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_hold_pct: Option<u8>,
    /// The first mate of each scope (#1259, [`first_mate`]): scope → crewmate id; `""` is the crewmates in no group, any
    /// other scope is a group id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub first_mates: std::collections::BTreeMap<String, String>,
    /// scope → the name of a first mate archived since the owner was last told ([`first_mate`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub first_mate_archived: std::collections::BTreeMap<String, String>,
}

/// The path of the verified GitHub webhook on the hook server, under the operator's public URL.
pub const GITHUB_WEBHOOK_PATH: &str = "/github/webhook";

impl CrewSettings {
    /// `mode` as this crew lets it stand: Bypass is Ask where the crew does not allow it.
    pub fn allowed(&self, mode: Mode) -> Mode {
        match mode {
            Mode::Bypass if !self.allow_bypass => Mode::Ask,
            m => m,
        }
    }

    /// Where GitHub posts deliveries: the public URL plus [`GITHUB_WEBHOOK_PATH`]. `None` without a public URL.
    pub fn webhook_url(&self) -> Option<String> {
        self.public_url
            .as_deref()
            .map(|u| format!("{u}{GITHUB_WEBHOOK_PATH}"))
    }
}

/// The public URL as the setting keeps it: `Ok(None)` for blank (webhooks off), else an `https` URL with a host
/// and no credentials, query or fragment, without a trailing slash. Anything else is an error that says why:
/// GitHub sends the payloads to it, so a plain-http or credentialed URL would expose them.
pub fn normalize_public_url(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    normalize_https_url(raw, "public_url", ": GitHub's payloads cross the internet").map(Some)
}

/// An `https` URL as hostd keeps one (`public_url`, a group's repositories): a host and no user name,
/// password, query or fragment, no trailing slash, at most 200 characters. `what` names it in the errors;
/// `why_https` ends the error of another scheme.
pub(crate) fn normalize_https_url(
    raw: &str,
    what: &str,
    why_https: &str,
) -> Result<String, String> {
    if raw.len() > 200 {
        return Err(format!("{what} is longer than 200 characters"));
    }
    let url = url::Url::parse(raw).map_err(|e| format!("{what} is not a URL: {e}"))?;
    if url.scheme() != "https" {
        return Err(format!("{what} must be an https:// URL{why_https}"));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(format!("{what} has no host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!("{what} must not carry a user name or password"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(format!("{what} must not have a query or a fragment"));
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}

/// Agents at once when `crew.json` says nothing: a handful, so one busy server is not swamped by every crewmate
/// starting an agent (each a full CLI plus the tools it runs) while a normal crew never waits.
pub const DEFAULT_MAX_AGENTS: usize = 4;

fn default_max_agents() -> usize {
    DEFAULT_MAX_AGENTS
}

fn default_mode() -> Mode {
    Mode::Ask
}

impl Default for CrewSettings {
    fn default() -> Self {
        Self {
            plan_hold_pct: None,
            short_replies: true,
            short_replies_model: None,
            paused: false,
            max_agents: DEFAULT_MAX_AGENTS,
            agent_memory_max: None,
            heavy_memory_max: None,
            default_approval: Mode::Ask,
            allow_bypass: true,
            voice: Default::default(),
            public_url: None,
            refusal_limit: 3,
            first_mates: Default::default(),
            first_mate_archived: Default::default(),
        }
    }
}

/// `usage.jsonl` is rotated into `usage-<YYYY-MM-DD>.jsonl.gz` once it passes this, so the live file (read
/// whole by `crewmate_usage`) stays small and no total is lost.
const USAGE_MAX_BYTES: u64 = 1024 * 1024;

/// Rotated usage files kept per crewmate; the oldest are deleted past it. A day's rotation is a few hundred
/// KiB of gzip, so this bounds the history at about a year of heavy use in a few MiB.
const USAGE_KEEP_ROTATED: usize = 400;

/// Crewmates deleted by this process. Shared like the task logs (`tasklog::LOGS`), because handlers build their own
/// stores over the same files. Ids are never reused, so it only grows by one per delete.
static DELETED: parking_lot::Mutex<Vec<(PathBuf, String)>> = parking_lot::Mutex::new(Vec::new());

/// Held across a load-change-save of one crewmate's file by writers that race (a trigger's firing
/// stamps `last_fired` while `crewmate_triggers_set` replaces the triggers): the second to load sees
/// the first one's save instead of writing its older copy back. One lock for every store, like
/// `DELETED`: handlers build their own stores over the same files.
static CREWMATE_RMW: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

pub struct CrewStore {
    base: PathBuf,
    /// Where isolation lives, when crewmates run as their own users (`spawn::layout::Setup`).
    isolation: Option<super::spawn::layout::Setup>,
    /// Set when the server has isolation installed and no helper to run it: crewmates must not run at all.
    isolation_fault: Option<String>,
    /// The task log size below which it is never compacted (see `tasklog`); tests lower it.
    compact_min: u64,
    /// The size of `usage.jsonl` that rotates it ([`USAGE_MAX_BYTES`]); tests lower it.
    usage_max: u64,
    /// Rotated usage files kept ([`USAGE_KEEP_ROTATED`]); tests lower it.
    usage_keep: usize,
    /// Set by the hostd that handed over to its successor: the runner's writes (a task's state and steps, the engine session, the
    /// usage) go nowhere from then on, so the old hostd never writes over what the successor records (`runner::handoff`).
    frozen: std::sync::atomic::AtomicBool,
}

impl CrewStore {
    /// Adopts `<base>/bots` when it is the only store dir (see the module docs).
    pub fn new(base: &Path) -> Self {
        use atlas_core::crew::{Adopted, adopt_legacy_path};
        match adopt_legacy_path(&base.join(LEGACY_DIR), &base.join(DIR)) {
            // i18n-ignore: log
            Ok(Adopted::BothExist) => eprintln!(
                "atlas crew: {LEGACY_DIR}/ and {DIR}/ both exist in {}; using {DIR}/, {LEGACY_DIR}/ is left untouched",
                base.display()
            ),
            // i18n-ignore: log
            Ok(Adopted::Moved) => eprintln!("atlas crew: {LEGACY_DIR}/ moved to {DIR}/"),
            Ok(Adopted::Nothing) => {}
            // i18n-ignore: log
            Err(e) => eprintln!("atlas crew: cannot move {LEGACY_DIR}/ to {DIR}/: {e}"),
        }
        Self {
            base: base.to_path_buf(),
            isolation: None,
            isolation_fault: None,
            compact_min: tasklog::COMPACT_MIN,
            usage_max: USAGE_MAX_BYTES,
            usage_keep: USAGE_KEEP_ROTATED,
            frozen: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// From now on the runner's writes are dropped (this hostd has handed over).
    #[cfg(unix)]
    pub(crate) fn freeze(&self) {
        self.frozen.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn is_frozen(&self) -> bool {
        self.frozen.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A store whose task log is compacted from `bytes` on (tests: the default is 4 MiB).
    #[cfg(test)]
    pub(crate) fn with_compact_min(mut self, bytes: u64) -> Self {
        self.compact_min = bytes;
        self
    }

    /// This store with isolation set up (`None` leaves every crewmate where it always was).
    pub fn with_isolation(mut self, setup: Option<super::spawn::layout::Setup>) -> Self {
        self.isolation = setup;
        self
    }

    /// Where isolation lives, if it is on.
    pub fn isolation(&self) -> Option<&super::spawn::layout::Setup> {
        self.isolation.as_ref()
    }

    /// The isolated layout of crewmate `id`: `None` without a helper, and for anything that is not a
    /// crewmate id.
    pub fn isolated(&self, id: &str) -> Option<super::spawn::layout::Isolated> {
        self.isolation.as_ref()?.of(id)
    }

    /// Who runs git in `dir`: the crewmate itself, through the spawn helper, for a tree inside an isolated
    /// crewmate's directory (it controls that tree's git config, so hostd never runs git there), hostd
    /// for any other directory.
    pub fn git_in(&self, dir: &Path) -> super::gitrun::Git {
        #[cfg(unix)]
        if let Some(setup) = &self.isolation
            && let Some(iso) = setup.owner_of(dir)
        {
            return super::gitrun::Git::crewmate(&setup.socket, iso.user);
        }
        let _ = dir;
        super::gitrun::Git::local()
    }

    /// [`CrewStore::git_in`] for the checkout of crewmate `id`: with the crewmate's own `GITHUB_TOKEN` secret, if it
    /// has one, as the only GitHub credential its git processes get (see `gitrun::Git::with_token`).
    pub fn git_for_checkout(&self, id: &str, dir: &Path) -> super::gitrun::Git {
        self.git_in(dir)
            .with_token(self.secret_value(id, "GITHUB_TOKEN"))
    }

    /// Why crewmates cannot run on this server, when isolation is installed but its helper is missing
    /// (`layout::Detected::Missing`): every task is refused with this text.
    pub fn isolation_fault(&self) -> Option<&str> {
        self.isolation_fault.as_deref()
    }

    /// This store with `fault` as [`CrewStore::isolation_fault`].
    pub fn with_isolation_fault(mut self, fault: Option<String>) -> Self {
        self.isolation_fault = fault;
        self
    }

    /// `<base>/crew/<id>/`
    pub fn crewmate_dir(&self, id: &str) -> PathBuf {
        crewmate_dir_in(&self.base, id)
    }

    /// `<crewmate_dir>/memory.md`, or under isolation the file in the crewmate's own directory: the
    /// agent appends to it (the prompt names it), and it cannot enter the crew home.
    pub fn memory_path(&self, id: &str) -> PathBuf {
        match self.isolated(id) {
            Some(iso) => iso.memory(),
            None => self.crewmate_dir(id).join("memory.md"),
        }
    }

    /// `<crewmate_dir>/tasks.jsonl`
    pub fn tasks_path(&self, id: &str) -> PathBuf {
        self.crewmate_dir(id).join("tasks.jsonl")
    }

    /// The lock of a load-change-save of `crewmate.json` (see `CREWMATE_RMW`): take it before
    /// `load_crewmate`, drop it after `save_crewmate`. Never call it again while held.
    pub(crate) fn lock_crewmate_update(&self) -> parking_lot::MutexGuard<'static, ()> {
        CREWMATE_RMW.lock()
    }

    /// Write `crewmate.json` atomically, 0600.
    pub fn save_crewmate(&self, crewmate: &Crewmate) -> io::Result<()> {
        let dir = self.writable_dir(&crewmate.id)?;
        let (bare, gates) = trigger_gate::split(crewmate);
        let (bare, per_subject) = session_subject::split(bare);
        let data = serde_json::to_vec_pretty(&bare)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&dir.join(FILE), &data)?;
        trigger_gate::write(&dir, &gates)?;
        session_subject::write(&dir, &per_subject)?;
        // The pre-Crew name must not shadow what was just written.
        let _ = std::fs::remove_file(dir.join(LEGACY_FILE));
        Ok(())
    }

    pub fn load_crewmate(&self, id: &str) -> io::Result<Crewmate> {
        let dir = self.crewmate_dir(id);
        let data = match std::fs::read(dir.join(FILE)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => std::fs::read(dir.join(LEGACY_FILE))?,
            other => other?,
        };
        let mut crewmate: Crewmate = serde_json::from_slice(&data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        trigger_gate::merge(&dir, &mut crewmate);
        session_subject::merge(&dir, &mut crewmate);
        Ok(crewmate)
    }

    /// Every crewmate on disk. One that cannot be read is skipped so the rest still list, and named
    /// in hostd's log (`atlas crew logs`): a file this version cannot parse must never vanish silently.
    pub fn list_crewmates(&self) -> Vec<Crewmate> {
        let dir = self.base.join(DIR);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return vec![];
        };
        rd.filter_map(|e| {
            let e = e.ok()?;
            let id = e.file_name().to_string_lossy().to_string();
            // A crewmate is a folder: a file beside them (`place`'s record) is nobody.
            if is_not_a_crewmate(&id) || e.path().is_file() {
                return None;
            }
            self.load_crewmate(&id)
                .inspect_err(|err| {
                    // No definition at all: a folder of records only (audit, approvals), not a damaged crewmate.
                    if err.kind() != io::ErrorKind::NotFound {
                        // i18n-ignore: log
                        eprintln!("atlas crew: crewmate {id} skipped, unreadable: {err}")
                    }
                })
                .ok()
        })
        .collect()
    }

    /// The directory of every crewmate on disk, whether or not its definition can be read: housekeeping (the
    /// stale-upload sweep) has to reach the dir of a crewmate `list_crewmates` skips.
    pub(crate) fn list_crewmate_dirs(&self) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(self.base.join(DIR)) else {
            return vec![];
        };
        rd.filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter(|e| !is_not_a_crewmate(&e.file_name().to_string_lossy()))
            .map(|e| e.path())
            .collect()
    }

    /// Remove `crew/<id>/` and refuse every later write to it (`is_deleted`): a turn that was still
    /// running recorded its end with `append_task`, which recreated the directory without its
    /// `crewmate.json`.
    ///
    /// The directory is renamed out of `crew/` first (one atomic step, under the locks every writer takes) and removed
    /// from there: `remove_dir_all` on the live path fails with "Directory not empty" when anything makes a file in it
    /// while it walks it (a read of the task log saving `tasks.idx`, an audit line, a runner's last write), and leaves
    /// the folder half removed. Under its new name no path a writer holds reaches it.
    pub fn delete_crewmate_dir(&self, id: &str) -> io::Result<()> {
        let dir = self.crewmate_dir(id);
        let mut deleted = DELETED.lock();
        deleted.push((self.base.clone(), id.to_string()));
        // The index of its task log goes with it (its lock is taken after `DELETED`, as by every write), and stays held
        // across the rename: no read is half way into the log, saving its index, while the folder moves.
        let aside = {
            let mut logs = tasklog::LOGS.lock();
            if let Some(logs) = logs.as_mut() {
                logs.remove(&self.tasks_path(id));
            }
            self.set_aside(&dir, id)
        };
        drop(deleted);
        let gone = match aside {
            Ok(Some(aside)) => aside,
            Ok(None) => return Ok(()),
            // Not movable (another filesystem, a handle open on Windows): removed where it is, as before.
            Err(_) => dir,
        };
        match std::fs::remove_dir_all(&gone) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Remove what a crash left in `crew-deleted/` between the rename and the removal of a delete. Blocking: the
    /// server runs it on a thread of its own. A link is unlinked, never followed, so nothing outside is removed.
    pub(crate) fn sweep_deleted(&self) {
        let trash = self.base.join(TRASH);
        // A `crew-deleted` that is itself a link is not ours to empty.
        if !std::fs::symlink_metadata(&trash).is_ok_and(|m| m.is_dir()) {
            return;
        }
        let Ok(rd) = std::fs::read_dir(&trash) else {
            return;
        };
        for e in rd.filter_map(Result::ok) {
            let path = e.path();
            let res = if e.file_type().is_ok_and(|t| t.is_dir()) {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            match res {
                // i18n-ignore: log
                Ok(()) => eprintln!(
                    "atlas crew: removed {}, left by a delete that was cut short",
                    path.display()
                ),
                // i18n-ignore: log
                Err(err) => eprintln!("atlas crew: cannot remove {}: {err}", path.display()),
            }
        }
    }

    /// Move `dir` to a name nothing resolves: `Ok(None)` when there is no such folder.
    fn set_aside(&self, dir: &Path, id: &str) -> io::Result<Option<PathBuf>> {
        static NTH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let trash = self.base.join(TRASH);
        std::fs::create_dir_all(&trash)?;
        let aside = trash.join(format!(
            "{id}-{}-{}",
            std::process::id(),
            NTH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        match std::fs::rename(dir, &aside) {
            Ok(()) => Ok(Some(aside)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Whether this crewmate was deleted: nothing may be written for it any more.
    pub fn is_deleted(&self, id: &str) -> bool {
        DELETED
            .lock()
            .iter()
            .any(|(base, d)| *base == self.base && d == id)
    }

    /// Run `f` on `crew/<id>/` (not created) holding the lock `delete_crewmate_dir` holds while it removes,
    /// so what `f` checks and writes is before a delete (and removed by it) or after (and `None`).
    pub(crate) fn with_live_dir<R>(&self, id: &str, f: impl FnOnce(&Path) -> R) -> Option<R> {
        let deleted = DELETED.lock();
        if deleted.iter().any(|(b, d)| *b == self.base && d == id) {
            return None;
        }
        Some(f(&self.crewmate_dir(id)))
    }

    /// `crew/<id>/`, created; an error for a deleted crewmate. Every write goes through here.
    fn writable_dir(&self, id: &str) -> io::Result<PathBuf> {
        let dir = self.crewmate_dir(id);
        // Under the lock `delete_crewmate_dir` holds while it removes, so a write is either before
        // the delete (and removed by it) or after it (and refused), never in between.
        let deleted = DELETED.lock();
        if deleted.iter().any(|(b, d)| *b == self.base && d == id) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("crewmate {id} was deleted"),
            ));
        }
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// Run `f` on the task log of `crewmate_id`, brought up to date with the file, holding the one lock
    /// every task write takes. `create`: a log that does not exist yet is started (a write); a read of a
    /// crewmate with no log gets `None` and leaves nothing behind.
    fn with_log<R>(
        &self,
        crewmate_id: &str,
        create: bool,
        f: impl FnOnce(&Path, &mut tasklog::TaskLog) -> R,
    ) -> Option<R> {
        let path = self.tasks_path(crewmate_id);
        let mut guard = tasklog::LOGS.lock();
        let logs = guard.get_or_insert_with(Default::default);
        if !create && !logs.contains_key(&path) && !path.exists() {
            return None;
        }
        let log = logs.entry(path.clone()).or_default();
        log.sync(&path);
        Some(f(&path, log))
    }

    /// Append a JSON line to `tasks.jsonl`: `task` as it stands, the last line of an id wins.
    /// For a task that is already stored and may be changing under you, use [`Self::update_task`]
    /// (a change from a hook route or a handler) or [`Self::append_runner_state`] (the runner's copy).
    pub fn append_task(&self, crewmate_id: &str, task: &Task) -> io::Result<()> {
        if self.is_frozen() {
            return Ok(());
        }
        self.writable_dir(crewmate_id)?;
        self.with_log(crewmate_id, true, |path, log| {
            log.push_task(path, task, self.compact_min)
        })
        .expect("a log is created on write")
    }

    /// Change the stored task `task_id` with `f` and append it, as one step: nothing else writes a task
    /// between the read and the append, so a change made meanwhile is never overwritten by a stale copy.
    /// `Ok(None)` when there is no such task (nothing is written); `f`'s error writes nothing either.
    /// `f` runs under the task-log lock: it must not call the store.
    pub fn update_task<R>(
        &self,
        crewmate_id: &str,
        task_id: &str,
        f: impl FnOnce(&mut Task) -> Result<R, String>,
    ) -> Result<Option<(Task, R)>, String> {
        self.with_log(crewmate_id, false, |path, log| {
            let Some(mut task) = log.get(task_id).cloned() else {
                return Ok(None);
            };
            let out = f(&mut task)?;
            log.push_task(path, &task, self.compact_min)
                .map_err(|e| format!("cannot record task {task_id}: {e}"))?;
            Ok(Some((task, out)))
        })
        .unwrap_or(Ok(None))
    }

    /// Append the runner's copy of a running task. The runner holds that copy for the whole run, while
    /// hook routes record on the stored task what only they write: the `ui` mark (it only ever turns
    /// on), the agent's captures (`attachments`) and the open question (`ask`). Those are taken from the
    /// stored task, so the runner's next title or step never takes them back (a `ui` task once ended
    /// `done` without its captures that way). Everything else is the runner's.
    pub fn append_runner_state(&self, crewmate_id: &str, task: &Task) -> io::Result<()> {
        if self.is_frozen() {
            return Ok(());
        }
        self.writable_dir(crewmate_id)?;
        self.with_log(crewmate_id, true, |path, log| {
            let mut snapshot = task.clone();
            if let Some(stored) = log.get(&task.id) {
                // The store is the arbiter of a cancel: the runner's copy still says queued, preparing or running
                // (it was made before the cancel), and appending it would un-cancel the task and let its agent
                // start (#292). Only the runner's own end (`finish_task`) restates a cancelled task, as cancelled.
                if stored.state == TaskState::Cancelled && snapshot.state != TaskState::Cancelled {
                    return Ok(());
                }
                snapshot.adopt_hook_fields(stored);
            }
            log.push_task(path, &snapshot, self.compact_min)
        })
        .expect("a log is created on write")
    }

    /// `task` (the runner's copy of a running task) with what the hook routes recorded on the stored one, when that
    /// differs from the copy: what a push must carry so a client never reads the copy's gaps as changes (`waiting_on`
    /// missing is `phase running`, `ask` missing is a question gone). `None` when the copy already says it all.
    pub(crate) fn with_hook_fields(&self, crewmate_id: &str, task: &Task) -> Option<Task> {
        self.with_log(crewmate_id, false, |_, log| {
            let stored = log.get(&task.id)?;
            // Compared first: nearly every push is of a copy that already says it all, and cloning a task with its steps
            // for each of them is what this must not cost.
            let ended = matches!(
                task.state,
                TaskState::Done | TaskState::Failed | TaskState::Cancelled
            );
            let same = (task.ui || !stored.ui)
                && task.attachments == stored.attachments
                && task.ask == stored.ask
                && task.deliveries == stored.deliveries
                && task.needs == stored.needs
                && (task.run.taint.is_some() || stored.run.taint.is_none())
                && task.run.waiting_on
                    == if ended {
                        None
                    } else {
                        stored.run.waiting_on.clone()
                    };
            if same {
                return None;
            }
            let mut merged = task.clone();
            merged.adopt_hook_fields(stored);
            Some(merged)
        })
        .flatten()
    }

    /// Record one more step of a task that already has a record: a line of the step alone, not the
    /// task again with every step so far (a 50-step task wrote 50 copies of its prompt). `NotFound`
    /// when the task has no record: the caller records it whole with [`Self::append_runner_state`].
    pub fn append_step(&self, crewmate_id: &str, task_id: &str, step: &Step) -> io::Result<()> {
        if self.is_frozen() {
            return Ok(());
        }
        self.with_log(crewmate_id, false, |path, log| {
            log.push_step(path, task_id, step, self.compact_min)
        })
        .unwrap_or_else(|| {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("crewmate {crewmate_id} has no task log"),
            ))
        })
    }

    /// The stored state of one task. Reads the index, never the file.
    pub fn task(&self, crewmate_id: &str, task_id: &str) -> Option<Task> {
        self.with_log(crewmate_id, false, |_, log| log.get(task_id).cloned())
            .flatten()
    }

    /// What `trigger_id` of `crewmate_id` started: how many tasks since `since` (unix seconds) and when the latest
    /// one was made. The gate's cooldown and hourly cap read it, so they hold across a restart.
    pub(crate) fn trigger_fires(
        &self,
        crewmate_id: &str,
        trigger_id: &str,
        since: u64,
    ) -> (usize, Option<u64>) {
        self.with_log(crewmate_id, false, |_, log| {
            log.trigger_fires(trigger_id, since)
        })
        .unwrap_or((0, None))
    }

    /// The tasks of a crewmate: last state per id, newest first (by creation), up to `limit`.
    pub fn read_tasks(&self, crewmate_id: &str, limit: usize) -> Vec<Task> {
        self.with_log(crewmate_id, false, |_, log| log.newest(limit))
            .unwrap_or_default()
    }

    /// Walk every task of a crewmate, last state per id, in no order, without copying the log (`read_tasks` clones what
    /// it returns). `f` runs under the task-log lock: it must be quick and must not call the store.
    pub fn scan_tasks(&self, crewmate_id: &str, mut f: impl FnMut(&Task)) {
        self.with_log(crewmate_id, false, |_, log| log.for_each(&mut f));
    }

    pub fn read_memory(&self, crewmate_id: &str) -> String {
        let path = self.memory_path(crewmate_id);
        if self.isolated(crewmate_id).is_some() {
            // The crewmate owns the directory's content: never follow a link it planted there.
            return super::spawn::layout::read_nofollow(&path).unwrap_or_default();
        }
        crate::fs::read_text_capped(&path, memory::READ_MAX).unwrap_or_default()
    }

    /// Write `memory.md`, truncating at [`crate::crew::memory::CAP_BYTES`] (on a character boundary).
    pub fn write_memory(&self, crewmate_id: &str, text: &str) -> io::Result<()> {
        self.writable_dir(crewmate_id)?;
        let mut end = text.len().min(crate::crew::memory::CAP_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.write_memory_raw(crewmate_id, &text[..end])
    }

    /// `<crewmate_dir>/session.json`: the one engine session a crewmate had before each task got its own
    /// ([`Self::task_session_path`]). Never written any more; read only to continue a task that began before the change.
    pub fn session_path(&self, id: &str) -> PathBuf {
        self.crewmate_dir(id).join("session.json")
    }

    /// `<crewmate_dir>/sessions/<task>.json`: the engine session of one task. A task and its follow-up turns (an answered
    /// card, a delegated task's result, a resume after a restart or a held call) continue it; a new task starts a new one, so
    /// two tasks of a crewmate that run at once never share, or overwrite, a session.
    pub fn task_session_path(&self, id: &str, task: &str) -> PathBuf {
        self.crewmate_dir(id)
            .join("sessions")
            .join(format!("{task}.json"))
    }

    /// The engine session of `task`: its own file, else (`inherit_legacy`: the task began before sessions were per task)
    /// the crewmate's old `session.json`, else none.
    pub fn load_task_session(&self, id: &str, task: &str, inherit_legacy: bool) -> CrewmateSession {
        if is_file_name(task)
            && let Ok(data) = std::fs::read(self.task_session_path(id, task))
        {
            return serde_json::from_slice(&data).unwrap_or_default();
        }
        if inherit_legacy {
            self.load_session(id)
        } else {
            CrewmateSession::default()
        }
    }

    /// Whether `task` has a session file of its own (a task that never ran a turn has none; an empty one, written when a
    /// conversation could not be continued, counts: the task decided).
    pub fn has_task_session(&self, id: &str, task: &str) -> bool {
        is_file_name(task) && self.task_session_path(id, task).is_file()
    }

    pub fn save_task_session(
        &self,
        id: &str,
        task: &str,
        session: &CrewmateSession,
    ) -> io::Result<()> {
        if self.is_frozen() {
            return Ok(());
        }
        if !is_file_name(task) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a task id is a plain name",
            ));
        }
        self.writable_dir(id)?;
        let path = self.task_session_path(id, task);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let data = serde_json::to_vec(session)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&path, &data)
    }

    /// Whether the engine session `session_id` is stored for a task of this crewmate other than `task` (or is the old
    /// `session.json`'s): a session that is not `task`'s to take.
    pub fn session_stored_by_other(&self, id: &str, task: &str, session_id: &str) -> bool {
        let own = format!("{task}.json");
        let held = |data: Vec<u8>| {
            serde_json::from_slice::<CrewmateSession>(&data)
                .is_ok_and(|s| s.session_id.as_deref() == Some(session_id))
        };
        let in_dir = std::fs::read_dir(self.crewmate_dir(id).join("sessions"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy() != own)
            .any(|e| std::fs::read(e.path()).is_ok_and(held));
        in_dir || self.load_session(id).session_id.as_deref() == Some(session_id)
    }

    /// `<crewmate_dir>/engine_state.json`: the level and model the engine last ran this crewmate's session at (`Observed`).
    pub fn engine_observed_path(&self, id: &str) -> PathBuf {
        self.crewmate_dir(id).join("engine_state.json")
    }

    /// What the engine last said it ran at; nothing before the first turn that tells (only omp does).
    pub fn load_engine_observed(&self, id: &str) -> Option<Observed> {
        serde_json::from_slice(&std::fs::read(self.engine_observed_path(id)).ok()?).ok()
    }

    /// Keep what a turn's engine ran at, for `crewmate_list`. Written only when it changed.
    pub fn save_engine_observed(&self, id: &str, seen: &Observed) -> io::Result<()> {
        if self.is_frozen() || self.load_engine_observed(id).as_ref() == Some(seen) {
            return Ok(());
        }
        self.writable_dir(id)?;
        let data =
            serde_json::to_vec(seen).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&self.engine_observed_path(id), &data)
    }

    pub fn load_session(&self, id: &str) -> CrewmateSession {
        let Ok(data) = std::fs::read(self.session_path(id)) else {
            return CrewmateSession::default();
        };
        serde_json::from_slice(&data).unwrap_or_default()
    }

    pub fn save_session(&self, id: &str, session: &CrewmateSession) -> io::Result<()> {
        if self.is_frozen() {
            return Ok(());
        }
        self.writable_dir(id)?;
        let data = serde_json::to_vec(session)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&self.session_path(id), &data)
    }

    /// Append a usage record to `<crewmate_dir>/usage.jsonl` with engine_kind + timestamp, for a turn that belongs to
    /// no task of this crewmate's log. Past [`USAGE_MAX_BYTES`] the file is rotated (see [`usage::rotate`]);
    /// [`Self::read_usage`] sums both.
    pub fn append_usage(
        &self,
        crewmate_id: &str,
        engine_kind: &str,
        ts: u64,
        usage: &UsageRecord,
    ) -> io::Result<()> {
        self.write_usage(crewmate_id, engine_kind, ts, None, usage)
    }

    /// [`Self::append_usage`] for a turn of the task `task_id`: the record names it (`task_id`), so what a task spent is
    /// readable from the file and a window of records can be told from the tasks of that window. Records written before
    /// this existed have no `task_id`.
    pub fn append_usage_of_task(
        &self,
        crewmate_id: &str,
        engine_kind: &str,
        ts: u64,
        task_id: &str,
        usage: &UsageRecord,
    ) -> io::Result<()> {
        self.write_usage(crewmate_id, engine_kind, ts, Some(task_id), usage)
    }

    fn write_usage(
        &self,
        crewmate_id: &str,
        engine_kind: &str,
        ts: u64,
        task_id: Option<&str>,
        usage: &UsageRecord,
    ) -> io::Result<()> {
        if self.is_frozen() {
            return Ok(());
        }
        let dir = self.writable_dir(crewmate_id)?;
        let mut rec = serde_json::to_value(usage).unwrap_or_default();
        rec["engine"] = serde_json::json!(engine_kind);
        rec["ts"] = serde_json::json!(ts);
        if let Some(t) = task_id {
            rec["task_id"] = serde_json::json!(t);
        }
        let path = dir.join(usage::LIVE);
        let len = jsonl::append_line(&path, &rec.to_string(), false)?;
        if len > self.usage_max
            && let Err(e) = usage::rotate(&dir, ts, self.usage_keep)
        {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot rotate {}: {e}", path.display());
        }
        Ok(())
    }

    /// Read usage records for aggregation. `crewmate_id = None` → all crewmates.
    pub fn read_usage(&self, crewmate_id: Option<&str>, since: u64) -> Vec<serde_json::Value> {
        self.read_usage_over(crewmate_id, since).0
    }

    /// [`Self::read_usage`], saying when a file was over its limit and not counted whole.
    pub fn read_usage_over(
        &self,
        crewmate_id: Option<&str>,
        since: u64,
    ) -> (Vec<serde_json::Value>, Option<atlas_core::progress::Coded>) {
        let mut over = None;
        let mut out = Vec::new();
        let dirs: Vec<_> = if let Some(id) = crewmate_id {
            vec![self.crewmate_dir(id)]
        } else {
            let Ok(rd) = std::fs::read_dir(self.base.join(DIR)) else {
                return (out, over);
            };
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    !p.file_name()
                        .is_some_and(|n| is_not_a_crewmate(&n.to_string_lossy()))
                })
                .collect()
        };
        for d in dirs {
            let id_from_dir = d.file_name().map(|n| n.to_string_lossy().to_string());
            for line in usage::read_lines(&d, since, &mut over) {
                if let Ok(mut rec) = serde_json::from_str::<serde_json::Value>(&line)
                    && rec["ts"].as_u64().unwrap_or(0) >= since
                {
                    if let Some(id) = &id_from_dir {
                        rec["crewmate_id"] = serde_json::json!(id);
                    }
                    out.push(rec);
                }
            }
        }
        (out, over)
    }

    /// `<base>/crew/reviews.jsonl`: the reviews hostd saw each crewmate post (`reviewed`), the evidence of `review:
    /// {by_crewmate}` of a merge condition.
    pub(crate) fn review_ledger_path(&self) -> std::path::PathBuf {
        self.base.join(DIR).join("reviews.jsonl")
    }

    /// `<base>/crew.json`
    pub fn crew_settings_path(&self) -> std::path::PathBuf {
        self.base.join("crew.json")
    }

    /// The crew settings. A `crew.json` that cannot be read or parsed (a torn write, zero bytes after a crash)
    /// is NOT "defaults": the kill switch lives there, so the answer is `paused: true` and the file is left
    /// as it is (a restart reads it the same way) until [`Self::recover_crew_settings`].
    pub fn load_crew_settings(&self) -> CrewSettings {
        match self.read_crew_settings() {
            Ok(s) => s,
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: {} is unreadable ({e}); the crew stays paused until it is resumed",
                    self.crew_settings_path().display()
                );
                CrewSettings {
                    paused: true,
                    ..Default::default()
                }
            }
        }
    }

    fn read_crew_settings(&self) -> io::Result<CrewSettings> {
        match std::fs::read(self.crew_settings_path()) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(CrewSettings::default()),
            Err(e) => Err(e),
        }
    }

    /// Replace an unreadable `crew.json` with a fresh paused one, the old bytes kept as
    /// `crew.json.corrupt-<unix_ms>`. A no-op for a healthy or missing file. The one explicit way out of
    /// the fail-closed state (`crew_resume` calls it before it writes).
    pub fn recover_crew_settings(&self) -> io::Result<()> {
        if self.read_crew_settings().is_ok() {
            return Ok(());
        }
        let aside = paths::set_aside_corrupt(&self.crew_settings_path())?;
        // i18n-ignore: log
        eprintln!(
            "atlas crew: unreadable crew.json kept as {}",
            aside.display()
        );
        self.save_crew_settings(&CrewSettings {
            paused: true,
            ..Default::default()
        })
    }

    /// Write `crew.json`. Refuses (InvalidData) while the file on disk is unreadable: writing the caller's
    /// view of it would persist `paused: false` from defaults. [`Self::recover_crew_settings`] first.
    pub fn save_crew_settings(&self, settings: &CrewSettings) -> io::Result<()> {
        if let Err(e) = self.read_crew_settings()
            && e.kind() == io::ErrorKind::InvalidData
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} is unreadable and was not overwritten: {e}",
                    self.crew_settings_path().display()
                ),
            ));
        }
        let data = serde_json::to_vec_pretty(settings)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&self.crew_settings_path(), &data)
    }
}

pub mod archive;
#[cfg(test)]
mod archive_tests;
pub mod first_mate;
pub mod group_config;
#[cfg(test)]
mod group_tests;
pub mod groups;
mod hooktoken;
pub mod org;
pub mod secrets;
pub(crate) use hooktoken::constant_time_eq;
#[cfg(test)]
mod log_tests;
#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod tests;
