//! Wire protocol: NDJSON over a unix socket, one multiplexed connection per client.
//!
//! - First client line: `{"hello":{"token":"<hex>","client":"desktop|cli|test","proto":2}}`;
//!   reply `{"ok":true,"data":{..info}}` or `{"ok":false,"error":"unauthorized"}` + close.
//! - Request `{"id":n,"cmd":"..","args":{..}}` → `{"id":n,"ok":true,"data":{..}}` |
//!   `{"id":n,"ok":false,"error":".."}`. A failure a client tells apart carries two more keys (additive; `error`
//!   stays the English every client has always shown): `{"id":n,"ok":false,"error":"..","code":"..","args":{..}}`,
//!   see [`Failure`] and [`REPLY_CODES`].
//! - Push (no `id`): `{"ev":"pty_output"|"pty_replay"|"pty_title"|"pty_activity"|"pty_exit"|"pty_dropped"|"pty_input"|"fs_event",..}`.
//!   `pty_input {pty, waiting}`: what was typed waits on a program that does not read it, or no longer does.
//!   `pty_input {pty, lost:false}`: the person typed again after `input_lost` (in `pty_list`: a restart of hostd may
//!   have lost input that was waiting).
//!   `pty_activity {pty}` goes to every attached connection (listeners too) at most once a second while the
//!   program prints; an older daemon simply never sends it.
//! - Every connection's outgoing queue is capped at 8 MiB (`pty::OUT_CAP`). A client that stops reading
//!   past that gets `{"ev":"pty_dropped","pty":"..","reason":"slow_client"}` and no more output for that pty
//!   (the pty reader and other clients are never held up); it re-sends `pty_attach` with `replay: true`
//!   (the last 2 MiB) and carries on. `pty_exit` and replies always get through. A broadcast (`lsp_*`,
//!   `agent_*`) skips a connection over the cap; that client re-syncs on reconnect.
//! - `pty_attach_raw` (first and only command on a connection): after its reply line the
//!   connection carries the pty's raw output bytes (replay first), no framing, until the pty
//!   exits (hostd closes) or the client closes. Terminal renderers use it: no JSON, no base64.
//! - `info` (and the handshake reply) reports `{version, proto, caps, pid, queued, ..}`; `queued` is
//!   `{total_bytes, cap_bytes, dropped, connections: [{conn, bytes}]}`: what is waiting to be written to each
//!   connection and how many clients were dropped for not reading. `caps` lists
//!   what this daemon can do (`pty_attach_raw`, `upgrade`); clients check it instead of
//!   guessing from error strings. A proto 1 daemon has no `caps` and cannot `upgrade`.
//! - `info.update` (cap `update`, optional, additive): `{installed, offered, channel, action, checked_at}`,
//!   what the last update check found, read from `~/.atlas/.update_check` (no network). `offered` is `null`
//!   and `action` `none` when the channel offers nothing newer; `action` is `update` when it does. The key is
//!   absent when no check of the followed channel is on record: `atlas_update_check` makes one. A phone only
//!   receives `{"ev":"atlas_update","stage":..,"message":..,"version":..}` pushes (scope `read`) while an
//!   `atlas_update` it or the desktop started runs.
//! - `upgrade {exe}`: live takeover. hostd starts `exe hostd --takeover`, hands it every live pty
//!   master fd over a unix socket (`SCM_RIGHTS`) plus session state, and exits. Children keep
//!   running; clients reconnect and reattach. See `handoff`.
//! - `lsp_*` commands (cap `lsp`): language-server features. `lsp_open {path, language_id,
//!   text, version}` → `{server, status, capabilities}` (`status`: ready|missing|disabled|
//!   crashed; first open of a language may download its server); `lsp_change`, `lsp_close`,
//!   `lsp_save`, `lsp_request {path, method, params, rid?}` (raw LSP result; `$/capabilities`
//!   gives the server's capabilities), `lsp_cancel {id: rid}`, `lsp_status` → `{servers}`,
//!   `lsp_apply_edit_result {id, applied}`. `lsp_open` also takes `root` (the worktree that opened it) and `overrides` (the user's
//!   `lsp.<language>` settings: `command`, `args`, `initialization_options`, `settings`,
//!   `disabled`) and replies with `reason` (why `missing`/`crashed`: `{code, message, hint?,
//!   command?, args?}`; `message` and `hint` are English, `args` (additive) holds the values they were written
//!   from so a client can write its own sentence for `code`, see `atlas_lsp::install::Failure`) and, for
//!   `disabled`, `supported` (languages that have a server).
//!   `lsp_catalog` (servers + what is installed), `lsp_install {name}`, `lsp_uninstall
//!   {name}`, `lsp_restart {name, root?}` and `lsp_log {name, lines?}` serve Settings →
//!   Languages and the status bar. Each status entry carries `label`, `version`, `source`
//!   (`path|managed|custom`), `log` and, once dead, `tail` (last stderr lines). Pushes to every connection: `lsp_diagnostics
//!   {path, version, diagnostics}`, `lsp_status {servers}` (full list on every change) and
//!   `lsp_apply_edit {id, edit}`. Positions are UTF-16 and paths absolute. Language servers
//!   are NOT handed over by `upgrade`: they die with the old daemon, so clients re-send
//!   `lsp_open` for every open document after reconnecting.

use std::collections::BTreeMap;

pub(crate) use atlas_core::progress::invalid_argument;
// What a caller without hostd answers too.
pub use atlas_core::progress::{EXEC_SPAWN_FAILED, FS_NOT_FOUND, Failure, INVALID_ARGUMENT};
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod values;
pub use values::{Mode, Scope, SecretText};

/// A field that is present (`null` included) is `Some`; only a missing one is `None` (via `#[serde(default)]`).
fn present<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

/// The wire protocol version, reported by `info` and sent in the `hello`.
///
/// Bump it on any NON-ADDITIVE change: a command or argument removed or renamed, a required argument
/// added, a reply key removed or given another meaning. A new command, a new optional argument or a new
/// reply key is additive and needs no bump. Atlas Mobile checks `info.proto` against its own
/// minimum (`kMinHostProto` in `apps/mobile/lib/core/protocol/protocol_version.dart`) and shows an
/// update state instead of per-command `bad request`: bump `kAppProto` there too. The golden tests
/// (`protocol_golden.rs`, `testdata/hostd/*.json`) fail when the shape changes without this moving.
pub const PROTO: u32 = 2;
/// The capability a client asks for with `push_wants` to be pushed `crew_run` and `crew_attention` (#696), and the one
/// `info.caps` lists on a crew server that has them.
pub const PUSH_RUN_EVENTS: &str = "crew_run_events";
/// The capability a client asks for with `push_wants` to be pushed `chat_run` and `chat_text` of a project's own agents
/// (`crate::chat`), and the one `info.caps` lists on a hostd that has the `chat_*` commands.
pub const PUSH_CHAT: &str = "chat_run";
/// The capability a client asks for with `push_wants` to be pushed `crew_text` chunks of a reply as it is written
/// (R12, #709), and the one `info.caps` lists on a crew server that has `crew_text_since`.
pub const PUSH_STREAM: &str = "crew_stream";
/// The capability a client asks for with `push_wants` to be pushed the revision of every change (`rev`, and a slimmer
/// `crewmate_task`) and `crew_resync` when it was cut off (R12, #709), and the one `info.caps` lists on a crew server that
/// has `crew_sync`.
pub const PUSH_SYNC: &str = "crew_sync";
/// Capabilities reported by `info`; the desktop gates features on these. `push`: the daemon takes a
/// phone's `push_register` and pushes about its plain agents (the phone registers only where it is).
/// `update`: `atlas_update_check` and `atlas_update` exist, and `info` may carry `update` (see below).
/// Windows has no live `upgrade`: pty handles cannot move to a successor the way Unix passes
/// master fds, so clients restart the daemon when it has no running terminal (see
/// `upgrade::decide`).
pub const TERM_AGENT_GUARD: &str = "term_agent_guard";

pub fn caps(crew_host: bool) -> Vec<&'static str> {
    // `push_wants` (every hostd, #696): a client chooses the pushes it gets beyond what every client always got.
    let mut v: Vec<&'static str> = vec![
        "pty_attach_raw",
        "lsp",
        "agents",
        // `rev`, `before`, `agents_overview`, the `agent_session` push and coded `agent.*` failures (`agents::serve`).
        "agent_sessions",
        "term_return",
        // `from_agent` on `pty_write` (#1558): what an agent types is checked where it is written. A client that
        // writes for an agent sends nothing to a hostd without this.
        TERM_AGENT_GUARD,
        // `short_code` beside `code` in pairing, invite and share replies: it finds this computer (`mobile::short_code`).
        "short_code",
        // `computer_*` and `folder_list`: the computers of one person (`crate::computers`).
        "computers",
        "push",
        "update",
        "push_wants",
        // `input_sha256` on `agent_approve`, on every hostd (a terminal agent's prompt as much as a crewmate's): an Allow of a
        // call whose input was left out of its `agent_approval` (`tool_input_omitted`) must carry the digest of the input the
        // client showed, or it is refused with `crew.approval.input_unseen` (#1186). A client sends it only after it has read
        // the input.
        "approval_input_proof",
        // The chat of a project's own agents: `chat_*` commands and pushes (`crate::chat`).
        PUSH_CHAT,
        crate::mail::CAP,
    ];
    #[cfg(unix)]
    v.push("upgrade");
    if crew_host {
        v.push("crew");
        // `crewmate_pause`, `crewmate_resume`, `crewmate_archive` and `status` in `crewmate_list`.
        v.push("crewmate_status");
        // Crew groups (#804): `group_*`, `crewmate_set_group`, the `group_changed` event, `group` on a listed crewmate.
        v.push("crew_groups");
        // The first mate (#1259): `crewmate_set_first_mate`, `crew_send`, `first_mate: true` on a listed crewmate and the
        // `crew.first_mate.*` codes.
        v.push("first_mate");
        // `group_pause` and `group_resume`, and `status` on a listed group (#685).
        v.push("group_status");
        // Slots and memory caps per group and per crewmate (#807): `max_agents` and `agent_memory_max` on a group,
        // `group_update` setting them, `crewmate_limits_set`, `limits` on a listed crewmate, `memory_budget` in
        // `crew_settings_get`, `waiting_for: "group busy"`.
        v.push("crew_limits");
        // CPU, disk and heavy-job limits (#710): `cpu_max_pct`, `io_read_bps_max`, `io_write_bps_max` and
        // `heavy_hold_minutes` on `crewmate_limits_set`, their `agent_` forms on `group_update`, the same keys in
        // `limits` of a listed crewmate, `crew_resources_get`, `crew_resources_set` and `crewmate_resources`.
        v.push("crew_resources");
        // `containers` on `crewmate_limits_set` and in `limits` of a listed crewmate, `containers_*` in the audit, the
        // `containers_needed` event: a crewmate's own rootless Docker (#969).
        v.push("crew_containers");
        // `group_instructions*`, `group_secret*`, `group_defaults_set`, `group` on `crewmate_create` (#805).
        v.push("group_config");
        // Secrets as leases (#705): `mode`, `description` and `allow_print` on `crewmate_secret_set` and
        // `group_secret_set`, `crewmate_secrets`, `crew_secret_revoke`, `crew_secret_restore`, `crew_secret_mode_set`,
        // `secrets` on `group_secrets`.
        v.push("crew_secrets");
        // Teams, a crewmate's team, `reports_to` and charter, a group's `mission` (#698): `team_*`, `crewmate_org_set`,
        // `crewmate_org_allow_delegation`, `teams` and `mission` on a listed group, `org` on a listed crewmate, the `team`
        // scope of `crew_policy_get` and `crew_policy_set`, `team` in `crew_policy_get` of a crewmate.
        v.push("crew_org");
        // `crew_audit_verify`, `crew_audit_head`, `crew_audit_key`: every audit line carries `prev_hash`, the chain is
        // verified and its heads are signed and pinned by clients (R14, #711).
        v.push("crew_audit_chain");
        // `crew_policy_get`, `crew_policy_set`, `rule` on an `agent_approval`, `started_by` on a task (#681).
        v.push("crew_policy");
        // `egress` on `crew_policy_set` and its reply, and on `crew_policy_get` (crewmate scope): what a crewmate may
        // reach on the network (#693).
        v.push("crew_egress");
        // The `notify` section of the crew policy (`crew_policy_get` replies with it, `crew_policy_set` takes it): who
        // hears which category of report, quiet hours, the burst window and the rate per crewmate; `task_failed`,
        // `budget` and `digest` push kinds (#691).
        v.push("crew_notify");
        // Tasks that are not the owner's wait on an `unattended_engine` card for an engine that cannot ask until the
        // crew policy allows it (`allow_unattended_engines` of `crew_policy_set`), and a listed crewmate on such an
        // engine says `unattended_engine: true` when it does (#687).
        v.push("unattended_engines");
        // `command_id` on `crewmate_task`, `crewmate_answer`, `crewmate_action_answer`, `crewmate_cancel` and
        // `agent_approve` (a crewmate's prompt): a repeat answers with the first result (#682).
        v.push("command_ids");
        // `route` on `crewmate_task` and `side` on a task: a message to a busy crewmate is answered at once.
        v.push("crew_side_answer");
        // `action_hash` on an `agent_approval` and on `agent_approve`, `grant_ttl_minutes` on `crew_policy_set` and
        // `crew_policy_get`, `reasked_after_restart` on an `agent_approval`, `approvals.jsonl` (#688). A client sends
        // the hash and the time to live only to a hostd that reports this.
        v.push("approval_records");

        // A held call of a headless claude or omp crewmate ends the run and continues the session after the answer
        // (`approvals` of the crew policy, the `approval` card, `suspended` and `suspendable` on `agent_approval`, #712).
        v.push("durable_approvals");
        // The limits of an automation (`cooldown_s`, `max_per_hour`, `missed`, `quiet_ok` on a trigger), `max_queued` on
        // `crewmate_limits_set`, `outcome` on a task, the `dropped` card, `trigger_skipped` and `task_dropped` in the
        // audit (#690). Routines are schedule triggers: `routines` of `crewmate_list` is always empty.
        v.push("start_gate");
        // `review` on a task that ended: branch, pull request, files, gate exit code, captures, a change to the profile
        // (`store::review`); the project tools and `gate` of a crewmate's agent, and `devenv_*` and `gate_run` in the
        // audit (#695). A client reads `review` when a task has one and needs nothing else.
        v.push("crew_review");
        // The `budget` section of the crew and crewmate policy (`crew_policy_get`, `crew_policy_set`), `budget` and
        // `over_budget` on a listed crewmate, the `budget` card (`waiting_task.action.kind`) answered `raise` or `stop`,
        // `crewmate_budget_raise`, `error_code` on a task, `budget_reached` and `budget_raised` in the audit (#692).
        v.push("crew_budget");
        // Delegation through hostd (#694): the `delegation` section of the crew policy (`crew_policy_get`, `crew_policy_set`),
        // the `delegation` card (`waiting_task.action.kind`) answered `allow` or `deny`, `run.parent`, `run.depth` and
        // `run.waiting_on` (`kind: "child"`) on a task with `source: "delegation"`, `usd` in `run.budget`, and `delegation`,
        // `delegation_refused` and `delegation_decided` in the audit.
        v.push("crew_delegation");
        // `crew_run {crewmate_id, task_id, seq, ts, event}` and `crew_attention {count}` pushes to a client that asked
        // for them with `push_wants {caps: ["crew_run_events"]}`, and the `crew_run_since` and `crew_attention`
        // commands (#696). A client that never says `push_wants` is pushed exactly what it always was.
        v.push(PUSH_RUN_EVENTS);
        // `capability_list`, `capability_set`, `crewmate_capability_set`, `capability_server_set`,
        // `capability_server_delete` and the `capability_changed` push (#704).
        v.push("crew_capabilities");
        // `crew_text {crewmate_id, task_id, message_id, offset, text, after_seq, end?, truncated?}` pushes to a client that
        // asked for them with `push_wants {caps: ["crew_stream"]}`, and the `crew_text_since` command (#709).
        v.push(PUSH_STREAM);
        // `crew_sync {since?, watch?, limit?}`: what changed after a cursor, `rev` on the pushes and `crew_resync` to a
        // client that asked for them with `push_wants {caps: ["crew_sync"]}` (#709).
        v.push(PUSH_SYNC);
        // A crewmate whose engine is `agui` (a remote AG-UI agent): `crew_agui_engine_get` and `crew_agui_engine_set`
        // (#706).
        v.push("agui");
        // `crew_dry_run`, `crew_replays` and `crewmate_recording_set` (R11, #708): what hostd would decide for a recorded task or
        // a timeline of events, rehearsed in a scratch hub that starts no process and reaches nothing.
        v.push("crew_dry_run");
        // `crew_value`, `crew_digest_get`, `crew_digest_set`, `crew_digest_list` (#701): digests and value reports.
        v.push("crew_value");
        // `crew_prs_ready`, `crew_prs_merge`, `crewmate_pr_watch` and the `merge_ready` attention entry (#1236, #1247).
        v.push("crew_prs");
        // Organization memory (#699): `knowledge_*` commands, the `knowledge_changed` push, `knowledge_injected`,
        // `knowledge_added`, `knowledge_changed`, `knowledge_refused` and `knowledge_policy_changed` in the audit, and the
        // agent tools `knowledge_add`, `knowledge_search`, `knowledge_retract`.
        v.push("crew_knowledge");
        // `crew_recruit_turn`: the crewmate being recruited answers in its own words, through the server's engine.
        v.push("crew_recruit_turn");
        // `crewmate_trigger_run {id, trigger}`: "Run now" for an automation, through the start gate.
        v.push("crew_trigger_run");
        // `session: fresh | continue` on `crewmate_update` and on a trigger, `session` on a listed crewmate: a new task carries on
        // the conversation of the crewmate's (or the automation's) last task, in a session file of its own (#1063).
        v.push("crew_session");
        // `session: per_subject` (#1323), on a crewmate and on a trigger: a new task carries on the conversation of the latest
        // task about the same GitHub issue or pull request, or the same Telegram chat. A server without it refuses the word.
        v.push("crew_session_subject");
        // `member_list`, `member_add`, `member_set`, `member_remove`, `member_assign` (owner only), `creator` and `steered_by` on
        // a task a member made, `Device::member` in `mobile_devices`, `crew.member.*` codes (#1254): people with a role on one
        // server. Absent on a server whose owner never added one, nothing about it changes.
        v.push("crew_members");
        // Channels per person (#1315): `crew_telegram_link {member}`, `member_prefs`, `member_prefs_set`, `follows` and `notify` on a
        // member, `channels` on a member of `member_list`, `escalation` in the notify policy, `ask_user {member}`, and
        // `crew.card.answered` for a second answer. A server with no member sends results and cards to the owner, as it did.
        v.push("crew_channels");
        // `member_leave`, `member_device_revoke`, `me`, `last_active` and `former` on `member_list`, and `member_list` for every
        // member (#1314): the People screen of a server.
        v.push("crew_people");
        // `invite_create`, `invite_list`, `invite_renew`, `invite_revoke` (owner only) and, for a device that is not paired yet,
        // `invite_preview` and `invite_redeem`, `crew.invite.*` codes, the `member_joined` push (#1313): join with a link.
        v.push("crew_invites");
        // `crew_presence_set`, `crew_presence` and the `crew_presence` push, `author` and `answer_by` on a task, `answered_by` on a
        // question and `device` on every `answered_by` (#1316): who wrote what and who is looking, on a server with members.
        v.push("crew_presence");
    }
    v
}
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Hello {
    pub token: String,
    #[serde(default)]
    pub client: String,
    #[serde(default)]
    pub proto: u32,
}

#[derive(Debug, Deserialize)]
pub struct Request {
    pub id: u64,
    /// Whose command this is when the connection is the Mac's relay to a crew server: `phone:<node id>`, the phone
    /// the Mac forwards for. Believed only on a connection that is no crewmate's and no phone's (`Hub::origin_of`).
    #[serde(default)]
    pub via: Option<String>,
    #[serde(flatten)]
    pub cmd: HostCmd,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyCreate {
    pub cwd: String,
    /// Empty = the user's login shell (`$SHELL -l`).
    #[serde(default)]
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "default_cols")]
    pub cols: u16,
    #[serde(default = "default_rows")]
    pub rows: u16,
    #[serde(default)]
    pub scope: Scope,
    #[serde(default)]
    pub title: Option<String>,
    /// `pty` (terminal) or `pipe` (stdin/stdout line protocol, e.g. omp rpc-ui).
    #[serde(default)]
    pub mode: Mode,
}

fn yes() -> bool {
    true
}
fn default_cols() -> u16 {
    80
}
fn default_rows() -> u16 {
    24
}
fn default_exec_timeout() -> u64 {
    60_000
}
fn default_lines() -> u32 {
    200
}
/// A pull request and the head commit whoever merges it was shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrAt {
    pub url: String,
    pub head: String,
}

impl std::fmt::Debug for SecretText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

impl std::ops::Deref for SecretText {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<&str> for SecretText {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

fn default_log_lines() -> usize {
    80
}
fn default_history_limit() -> usize {
    200
}

/// The most `crewmate_deleted` lines one `crew_audit_accept` takes (`reason: "contradicted"`).
pub const MAX_ACCEPTED_LINES: usize = 100;

/// A `crewmate_deleted` line of the crew log (`line_seq`, `line_hash`) the owner accepts for the crewmate of `log`
/// (`crewmate:<id>`), with the pin (`seq`, `hash`) their machine holds of that log: the pin is both the old and the
/// new head, so nothing of the log's history is replaced, and the server checks the line and, when it has the log,
/// the pin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedLine {
    pub log: String,
    pub seq: u64,
    pub hash: String,
    pub line_seq: u64,
    pub line_hash: String,
}

/// What the person has settled so far while recruiting a crewmate (`crew_recruit_turn`). Every field is optional.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RecruitDraft {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

/// One line of the recruiting conversation: `from` is `crewmate` or `person`.
#[derive(Debug, Clone, Deserialize)]
pub struct RecruitLine {
    pub from: String,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
pub enum HostCmd {
    PtyCreate(PtyCreate),
    PtyAttach {
        pty: String,
        #[serde(default)]
        replay: bool,
        /// `false`: title/exit events only (a raw stream carries the bytes).
        #[serde(default = "yes")]
        output: bool,
    },
    /// Turns the connection into a raw byte stream of this pty (see module docs).
    PtyAttachRaw {
        pty: String,
        #[serde(default)]
        replay: bool,
    },
    PtyDetach {
        pty: String,
    },
    PtyWrite {
        pty: String,
        data: String,
        /// An agent writes this (cap `term_agent_guard`): the value is its own terminal (`ATLAS_PTY_ID`, empty
        /// outside one). Refused with `term.agent_refused` unless another agent is at work there (`agent_input`).
        #[serde(default)]
        from_agent: Option<String>,
    },
    PtyResize {
        pty: String,
        cols: u16,
        rows: u16,
    },
    PtySignal {
        pty: String,
        signal: String,
    },
    PtyKill {
        pty: String,
    },
    /// What ending the terminal would end: `{loses, known, name, busy, helpers, commands, command_count}`
    /// (`close::running`).
    PtyRunning {
        pty: String,
    },
    /// End the terminal in `hold_ms`, unless `pty_restore` comes first: `{until_ms}`.
    PtyClose {
        pty: String,
        hold_ms: u64,
    },
    /// Withdraw a `pty_close`: `pty.not_held` when the time is up.
    PtyRestore {
        pty: String,
    },
    /// A shell (the user's login shell, like a desktop tab) in a registered folder of THIS computer, for a phone
    /// that has no `pty_create`: `project` (an id of `project_list`) and optionally one of its `worktree` ids.
    /// On a crew server: no argument = the crew home, `crewmate` = that crewmate's work tree. Ids only, never a
    /// path: `{pty}`; the phone attaches with `pty_attach`.
    PtyOpen {
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        worktree: Option<String>,
        #[serde(default)]
        crewmate: Option<String>,
    },
    /// The command that continues this terminal after a reboot (#1569). Empty `argv` drops it. Taken only from
    /// a process running inside the terminal; hostd stores it and runs it only on `pty_resume`.
    PtyResumeWith {
        pty: String,
        #[serde(default)]
        argv: Vec<String>,
    },
    /// A new shell where a lost terminal was (`pty_list` says `returned`), same id and screen. Runs nothing.
    PtyReturn {
        pty: String,
    },
    /// Run the registered command of a terminal that came back, or `dismiss` the offer.
    PtyResume {
        pty: String,
        #[serde(default)]
        dismiss: bool,
    },
    PtyList {},
    PtyInfo {
        pty: String,
    },
    PtyRead {
        pty: String,
        #[serde(default = "default_lines")]
        lines: u32,
    },
    PtyClear {
        pty: String,
    },
    Exec {
        cwd: String,
        argv: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        stdin: Option<String>,
        #[serde(default = "default_exec_timeout")]
        timeout_ms: u64,
    },
    FsList {
        path: String,
    },
    FsRead {
        path: String,
        #[serde(default)]
        max: Option<u64>,
        /// Byte offset to start reading at (chunked reads of big files).
        #[serde(default)]
        offset: Option<u64>,
    },
    FsWrite {
        path: String,
        data: String,
        #[serde(default)]
        mode: Option<u32>,
    },
    FsStat {
        path: String,
    },
    FsMkdir {
        path: String,
    },
    FsRename {
        from: String,
        to: String,
    },
    FsRemove {
        path: String,
        #[serde(default)]
        recursive: bool,
    },
    FsWatch {
        path: String,
        id: String,
    },
    FsUnwatch {
        id: String,
    },
    Info {},
    /// Ask the release channel now (`atlas update --check --json` of this daemon's own binary, which
    /// also refreshes the update cache `info.update` reads) and return that report:
    /// `{installed, channel, offered, tag, action}`, plus `{managed, manager, command}` when Homebrew or a
    /// system package owns this install (then `action` is `managed`/`package` and `command` is what to run).
    AtlasUpdateCheck {},
    /// Install the newer Atlas this channel offers (`atlas update --yes`, never `--downgrade`), detached
    /// from the daemon. Replies `{started: true, from, to}` at once and pushes `{ev: "atlas_update", stage,
    /// message, version}` (`stage`: downloading | installing | handing_off | done | failed). Refused when one
    /// runs already, when nothing newer is offered, or when a package manager owns this install. The
    /// terminal-host handoff ends this daemon: the client reconnects and `info.version` shows the new one.
    AtlasUpdate {},
    Upgrade {
        /// The `atlas` binary to take over with (must be this user's own, e.g. the freshly
        /// installed `~/.atlas/bin/atlas`).
        exe: String,
    },
    /// The daemon is about to be restarted on another version (`atlas crew update`): tell the connected clients, so they
    /// say "Updating" instead of "Can't reach" (`crate::upgrade::announce`).
    UpgradeAnnounce {
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        by: Option<String>,
    },
    Shutdown {},
    /// Open (or re-open after a reconnect) a document for language-server features.
    LspOpen {
        path: String,
        language_id: String,
        text: String,
        #[serde(default)]
        version: i64,
        /// The user's per-language customization (`lsp.<language>` settings).
        #[serde(default)]
        overrides: Option<Value>,
        /// Worktree root that opened the document: where a dependency file (`node_modules`, the cargo
        /// registry, Rust std) is served from, and the fallback when no project marker is found.
        #[serde(default)]
        root: Option<String>,
    },
    /// LSP `contentChanges` (incremental, UTF-16 positions), applied in order.
    LspChange {
        path: String,
        version: i64,
        changes: Vec<Value>,
    },
    LspClose {
        path: String,
    },
    LspSave {
        path: String,
        #[serde(default)]
        text: Option<String>,
    },
    /// Raw LSP request on the document's server; `$/capabilities` returns the server's
    /// capabilities. `rid` names the call for `lsp_cancel`.
    LspRequest {
        path: String,
        method: String,
        #[serde(default)]
        params: Value,
        #[serde(default)]
        rid: Option<String>,
    },
    LspCancel {
        id: String,
    },
    LspStatus {},
    /// Every known server with what is installed on this machine (never installs).
    LspCatalog {},
    /// Install or reinstall a managed server now (progress arrives as `lsp_status` pushes).
    LspInstall {
        name: String,
        /// Remove Atlas's managed copy first (Settings → Editor → Languages → Update).
        #[serde(default)]
        reinstall: bool,
    },
    /// Remove Atlas's managed copy of a server (PATH binaries are never touched).
    LspUninstall {
        name: String,
    },
    /// Restart a server (all roots, or only `root`); open documents are replayed.
    LspRestart {
        name: String,
        #[serde(default)]
        root: Option<String>,
    },
    /// Tail of a server's stderr log: `{path, text}`.
    LspLog {
        name: String,
        #[serde(default = "default_log_lines")]
        lines: usize,
    },
    /// The client's answer to a pushed `lsp_apply_edit`.
    LspApplyEditResult {
        id: String,
        applied: bool,
    },
    /// Remember which pane runs `agent` in `cwd` (fallback for hooks without a pane key).
    AgentBind {
        pane: String,
        agent: String,
        cwd: String,
    },
    /// The pane's process exited: back to Idle.
    AgentPaneExited {
        pane: String,
    },
    /// `{panes: {pane_key: status}, hook_port, pending_approvals: [agent_approval event]}`.
    AgentStatusAll {},
    /// `{agents: [{id, label, setup, state: ok|missing|unknown}]}`: installed agents and whether
    /// their hooks report to Atlas (`atlas setup <agent> --check`).
    AgentIntegrations {},
    /// Answer a pending permission prompt (`agent_approval` push) by its `req`. `scope` says how far an allow
    /// reaches (`once`, the default, or `task`: the same kind of call for the rest of that task); `comment` is
    /// delivered to the agent with the decision (`crew::approval`).
    AgentApprove {
        pane: String,
        req: String,
        allow: bool,
        #[serde(default)]
        scope: crate::agents::ApproveScope,
        #[serde(default)]
        comment: Option<String>,
        /// Makes a repeat of this command harmless (`crew::store::receipts`): sent again with the same id, it
        /// answers with the first result and does not act again. A fresh id per user action, the same on a retry.
        #[serde(default)]
        command_id: Option<String>,
        /// The `action_hash` of the `agent_approval` the client showed. When it is not the one of the call that
        /// waits, the answer is refused with `crew.approval.stale` and the call keeps waiting. Absent: not checked
        /// (a client from before the hash).
        #[serde(default)]
        action_hash: Option<String>,
        /// The `sha256` of the input the client showed, for a call whose `agent_approval` left its input out
        /// (`tool_input_omitted: {bytes, sha256}`): the client read it with `agent_approval_input` and put it on screen.
        /// An `allow` of such a call without it, or with another digest, is refused with `crew.approval.input_unseen` and
        /// the call keeps waiting; a deny never needs it, nor does a call whose event holds its input (cap
        /// `approval_input_proof`).
        #[serde(default)]
        input_sha256: Option<String>,
    },
    /// The whole input of the call a pending permission prompt waits on: `{tool_input}`. The `agent_approval` event leaves an
    /// input too large for its ring out (`tool_input: null`, `tool_input_omitted: {bytes, sha256}`); a client that is to
    /// answer reads it here before it enables Allow. Read-only, for whoever may answer the prompt; once the prompt is answered
    /// or gone it is refused (`no such pending request`).
    AgentApprovalInput {
        pane: String,
        req: String,
    },
    /// Answer a pending permission prompt with what was heard (#648). hostd decides what the words mean
    /// (`crew::voice_card`): `{verdict: allow|deny|comment|needs_tap|unclear, comment?, reason?}`. An allow is
    /// once, and never for Bypass, a rail, a destructive call or an untrusted source.
    AgentApproveVoice {
        pane: String,
        req: String,
        transcript: String,
        #[serde(default)]
        lang: Option<String>,
    },
    /// Type `text` into the pane's terminal, then Enter, only while the agent is idle/done.
    /// With `steer` and an omp agent it is also allowed while the agent works: omp queues
    /// what is typed mid-turn as steering for the running turn.
    AgentSend {
        pane: String,
        text: String,
        #[serde(default)]
        steer: bool,
    },
    /// The pane's agent and every subagent it started, however deep, as flat nodes:
    /// `{nodes: [{id, parent, name, agent, model, status, task, duration_ms, tokens, cost,
    /// tool_count, now, report, updated_at}]}` (`agents::tree`). The root is `id: ""`.
    AgentTree {
        pane: String,
        /// Of a previous reply (cap `agent_sessions`): unchanged answers `{unchanged: true, rev}`.
        #[serde(default)]
        rev: Option<String>,
    },
    /// The agent's conversation from its session file as a timeline:
    /// `{items, messages, title, truncated, subagents}` (`agents::history`). Takes the pane,
    /// never a path: the file is the one hostd recorded for that pane; `sub` names one of
    /// its `subagents` to read that transcript instead.
    AgentHistory {
        pane: String,
        #[serde(default = "default_history_limit")]
        limit: usize,
        #[serde(default)]
        sub: Option<String>,
        /// Of a previous reply (cap `agent_sessions`): answers `{unchanged: true, rev}`, or `{rev, from, items,
        /// total}` when only items from `from` on changed. Sending it, even empty, also asks for `agent_session`
        /// pushes of this session.
        #[serde(default)]
        rev: Option<String>,
        /// The `limit` items before this index, for scrolling back.
        #[serde(default)]
        before: Option<usize>,
    },
    /// Every live agent of this computer (cap `agent_sessions`): `{rev, agents: [{pane, agent, title, project,
    /// worktree, state, since_ms, model, now, last, needs, subs: {running, waiting, done, failed}, figures?,
    /// reading?}]}`, or `{unchanged: true, rev}`.
    AgentsOverview {
        #[serde(default)]
        rev: Option<String>,
    },
    /// Interrupt the agent's running turn: Escape into its terminal, as a person would.
    AgentInterrupt {
        pane: String,
    },
    /// Start `agent` (a registry id: omp, claude, codex…) in a new terminal of project
    /// `project` (an id of `project_list`), optionally with a first prompt. The desktop owns
    /// tabs, so this goes through its control socket: `{pane}` of the new tab.
    AgentLaunch {
        project: String,
        agent: String,
        #[serde(default)]
        prompt: Option<String>,
        /// A worktree id of `worktree_list` (of `project`'s repo): the agent starts in that folder
        /// instead of the main checkout.
        #[serde(default)]
        worktree: Option<String>,
    },
    /// The repo of `project` and its worktrees: `{repoId, worktrees: [{id, path, name, branch, main,
    /// dirty, exists, portOffset}]}`, git state read live. SSH checkouts are not listed.
    WorktreeList {
        project: String,
    },
    /// New worktree of `project` (`atlas.yaml`'s `worktree:` setup/shared/seed run like on the desktop):
    /// `{worktree: {id, path, branch, base, portOffset, repoId, name}, setup: {ok, code, output}|null}`.
    /// `name` is slugged (empty = a sea name); `base` must be an existing ref.
    WorktreeCreate {
        project: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        base: Option<String>,
    },
    /// Remove a worktree only when nothing would be lost (the desktop's auto clean-up rule): `{removed:
    /// true, branch}` or `{kept: "dirty"|"secrets"|"unpushed"}`. Never forced, the branch is kept.
    WorktreeRemove {
        id: String,
    },
    /// Local projects of the desktop registry with their live service state.
    ProjectList {},
    /// One project's status, config, last log line per service and recent error count.
    ProjectDetail {
        id: String,
    },
    /// Service logs (`query` = search, case-insensitive substring or `/regex/`).
    ProjectLogs {
        id: String,
        #[serde(default)]
        service: Option<String>,
        #[serde(default)]
        lines: Option<u64>,
        #[serde(default)]
        query: Option<String>,
    },
    /// `op`: `restart` | `start` | `stop` one service (`service` required), `up` (start the stack
    /// detached) or `down` (stop the whole stack, like the desktop's stack stop; `service` is not
    /// used; nothing running answers `{}` too, a stack still alive after 10 s is an error).
    ProjectService {
        id: String,
        #[serde(default)]
        service: Option<String>,
        op: String,
    },
    /// Run an atlas.yaml action; ones with `confirm` need `confirmed: true`.
    ProjectAction {
        id: String,
        key: String,
        #[serde(default)]
        confirmed: bool,
    },
    /// `{branch, upstream, ab, entries: [{path, x, y, ...}]}`: porcelain v2 status of a project
    /// checkout (`root` is a registered project or worktree, never a free path).
    GitStatus {
        root: String,
    },
    /// `{files: [FileDiff], truncated}`: parsed diff, the index vs HEAD with `staged`, else the
    /// working tree plus untracked files; `path` narrows it to one file. Size-capped.
    GitDiff {
        root: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        staged: bool,
    },
    GitStage {
        root: String,
        paths: Vec<String>,
    },
    GitUnstage {
        root: String,
        paths: Vec<String>,
    },
    /// `git commit -F -` of what is staged: `{sha}`.
    GitCommit {
        root: String,
        message: String,
    },
    /// AI commit message from the staged diff, by the agent CLI of Settings → Git: `{message, agent,
    /// scope, withheld}`. Nothing is committed.
    GitCommitMessage {
        root: String,
    },
    /// Push the current branch (sets `origin` as upstream the first time): `{branch, output}`.
    GitPush {
        root: String,
    },
    /// `gh pr create`: `{url, number}`.
    GitPrCreate {
        root: String,
        title: String,
        body: String,
        #[serde(default)]
        base: Option<String>,
    },
    /// New one-time pairing code + this host's iroh address (desktop only).
    MobilePairStart {},
    MobileDevices {},
    MobileRevoke {
        node_id: String,
    },
    MobileSetScopes {
        node_id: String,
        scopes: Vec<crate::mobile::Scope>,
    },
    /// Give a paired phone a name of the owner's choosing (desktop only).
    MobileRename {
        node_id: String,
        name: String,
    },
    /// What a paired phone did lately, newest first: `{activity: [{ts, cmd, args}]}` (desktop only).
    MobileActivity {
        node_id: String,
        #[serde(default)]
        limit: Option<usize>,
    },
    CrewmateList {},
    CrewmateCreate {
        name: String,
        role: String,
        agent: String,
        /// The permission mode: `ask`, `edits`, `bypass`, `full`, or the legacy `auto` (= `bypass`). Without it (and
        /// without `mode`) the crew's `default_approval`.
        #[serde(default)]
        approval: Option<String>,
        /// The same, named `mode`; wins over `approval` when both are sent.
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        workdir: Option<String>,
        #[serde(default)]
        look: Option<crate::crew::store::CrewmateLook>,
        #[serde(default)]
        engine: Option<crate::crew::store::EngineConfig>,
        #[serde(default)]
        project: Option<crate::crew::store::ProjectRef>,
        /// Initial setup step; None = no setup needed.
        #[serde(default)]
        setup_step: Option<String>,
        /// Create it in this group (`crew.group.not_found` when there is none): what the request leaves out
        /// (permission mode, engine and model, automation authors) comes from the group's defaults (#805).
        #[serde(default)]
        group: Option<String>,
        /// Where its remote AG-UI agent is, for `engine {kind: "agui"}` (cap `agui`, #706): `{url, auth?: {header,
        /// scheme?, secret}, tools?}`, the same as `crew_agui_engine_set`, checked before the crewmate is made.
        /// Refused without that engine kind and from a crewmate's own agent.
        #[serde(default)]
        agui: Option<Value>,
    },
    CrewmateUpdate {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        agent: Option<String>,
        #[serde(default)]
        approval: Option<String>,
        #[serde(default)]
        look: Option<crate::crew::store::CrewmateLook>,
        #[serde(default)]
        engine: Option<crate::crew::store::EngineConfig>,
        /// `None` = don't touch; `Some(None)` (`null`) = unlink the project; `Some(Some(p))` = set it.
        #[serde(default, deserialize_with = "present")]
        project: Option<Option<crate::crew::store::ProjectRef>>,
        /// `None` = don't touch; `Some(None)` = clear (setup done); `Some(Some(s))` = set step.
        /// serde's default maps `null` to `None` like a missing key, so "Looks good" (which sends `null`) never
        /// ended the setup: `present` keeps `null` as `Some(None)`.
        #[serde(default, deserialize_with = "present")]
        setup_step: Option<Option<String>>,
        /// `None` = don't touch; `Some(None)` = clear (use crew default); `Some(Some(true/false))` = set.
        #[serde(default, deserialize_with = "present")]
        short_replies: Option<Option<bool>>,
        /// `Some(true)`: the agent ends each reply with a `spoken:` line for listening (#648).
        #[serde(default)]
        spoken_replies: Option<bool>,
        /// `fresh` (the default): every task starts a conversation of its own. `continue`: a new task carries on the last
        /// one's, in a session file of its own (#1063). `per_subject`: it carries on the latest task about the same GitHub
        /// issue or pull request, or Telegram chat (#1323, cap `crew_session_subject`). Owner only; an automation can say it
        /// for itself (`session` of a trigger).
        #[serde(default)]
        session: Option<crate::crew::store::SessionMode>,
    },
    CrewmateDelete {
        id: String,
    },
    /// Stop one crewmate (cap `crewmate_status`): its running task is cancelled with the error `paused`, its
    /// queue is held and its triggers, routines and GitHub events start nothing. Other crewmates keep running.
    /// Replies `{id, status}`.
    CrewmatePause {
        id: String,
    },
    /// Undo `crewmate_pause` or `crewmate_archive`: the queue runs and the automations fire again.
    CrewmateResume {
        id: String,
    },
    /// Pause one crewmate and refuse its new tasks (`crew.crewmate.archived`). Every file stays;
    /// `crewmate_resume` restores it.
    CrewmateArchive {
        id: String,
    },
    /// Switch a crewmate's permission mode (owner clients only: Desktop, Mobile, the owner's Telegram chat).
    /// Applies from the next tool call, calls already waiting are re-decided at once. Replies with the
    /// crewmate as `crewmate_list` shows it; a refusal is coded (`crew.approval.*`, see [`REPLY_CODES`]).
    CrewmateSetApproval {
        id: String,
        /// `ask`, `edits` or `bypass` (nothing the crewmate does waits for a person). `full` reads as `bypass`.
        mode: String,
    },
    /// The crew groups of this crew server (cap `crew_groups`, #804): `{groups: [{id, name, projects, created_at,
    /// members: [crewmate id]}]}`, oldest first. Crewmates of no group are in the default group and are in none.
    GroupList {},
    /// A new group: `name` (1 to 40 characters, unique on the server without regard to case) and the repository
    /// URLs of its project (`projects`, https only, normalized). Replies with the group.
    GroupCreate {
        name: String,
        #[serde(default)]
        projects: Vec<String>,
    },
    /// Rename a group and/or replace its repositories and/or set its limits (cap `crew_limits`); what is absent
    /// stays. Replies with the group.
    GroupUpdate {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        projects: Option<Vec<String>>,
        /// Agents of the group at once (at least 1; `0` takes the limit off, the group then shares what the limited
        /// groups leave). The groups' limits may not add up to more than the server's `max_agents`
        /// (`crew.group.slots_over_server`).
        #[serde(default)]
        max_agents: Option<usize>,
        /// Bytes one agent of the group may use (at least 64 MiB; `0` takes it off, the server's cap applies).
        #[serde(default)]
        agent_memory_max: Option<u64>,
        /// Percent of one core a member's agents may use (cap `crew_resources`, #710; at least 10, `0` takes it off).
        #[serde(default)]
        agent_cpu_max_pct: Option<u32>,
        /// Bytes per second a member may read and write on the crew's disk (at least 1 MiB/s, `0` takes it off).
        #[serde(default)]
        agent_io_read_bps_max: Option<u64>,
        #[serde(default)]
        agent_io_write_bps_max: Option<u64>,
        /// Minutes a member's heavy-queue job may hold a slot: 1 to 1440, `0` is no limit, `-1` takes the setting off.
        #[serde(default)]
        agent_heavy_hold_minutes: Option<i64>,
        /// What the group is for (cap `crew_org`): at most 500 characters; `""` takes it off.
        #[serde(default)]
        mission: Option<String>,
    },
    /// Delete a group that has no members (`crew.group.not_empty` otherwise).
    GroupDelete {
        id: String,
    },
    /// Stop a whole group (cap `group_status`): the running tasks of its members are cancelled with the error
    /// `paused`, their queues are held and their triggers, routines and GitHub events start nothing, whatever the
    /// members' own status is. Other groups and the default group keep running. Replies the group (`status`
    /// `paused`); `crew.group.not_found` for an unknown id.
    GroupPause {
        id: String,
    },
    /// Undo `group_pause`: the members' queues run and their automations fire again (a member that is paused or
    /// archived itself stays so). Replies the group.
    GroupResume {
        id: String,
    },
    /// Set what one crewmate may use (cap `crew_limits`, `crew/<id>/limits.json`); what is absent stays. `memory_max`:
    /// bytes its agent may use (at least 64 MiB; `0` takes it off, its group's and then the server's cap apply).
    /// `concurrency`: tasks it runs at once, each in a worktree of its own (1 to 8; `0` takes it off, back to 1; only a
    /// crewmate with a Git project, `hostd.invalid_argument` otherwise). Replies with the crewmate as `crewmate_list`
    /// shows it.
    CrewmateLimitsSet {
        id: String,
        #[serde(default)]
        memory_max: Option<u64>,
        #[serde(default)]
        concurrency: Option<usize>,
        /// Tasks that may wait in its queue before an automatic start is dropped (cap `start_gate`): 1 to 1000, `0`
        /// takes it off (back to 20).
        #[serde(default)]
        max_queued: Option<usize>,
        /// Percent of one core its agents may use together (cap `crew_resources`, #710): at least 10, `0` takes it off
        /// (its group's, then the server's, applies).
        #[serde(default)]
        cpu_max_pct: Option<u32>,
        /// Bytes per second it may read and write on the crew's disk: at least 1 MiB/s, `0` takes it off.
        #[serde(default)]
        io_read_bps_max: Option<u64>,
        #[serde(default)]
        io_write_bps_max: Option<u64>,
        /// Minutes one of its heavy-queue jobs may hold a slot: 1 to 1440, `0` is no limit, `-1` takes the setting off.
        #[serde(default)]
        heavy_hold_minutes: Option<i64>,
        /// Whether this crewmate has containers: its own rootless Docker inside its own network namespace, started when a
        /// task needs it and stopped when it has been idle (cap `crew_containers`). `false` stops the daemon.
        #[serde(default)]
        containers: Option<bool>,
    },
    /// Put a crewmate in `group`, or back in the default group when `group` is absent or `null`. Replies with the
    /// crewmate as `crewmate_list` shows it.
    CrewmateSetGroup {
        id: String,
        #[serde(default)]
        group: Option<String>,
    },
    /// Make `id` the first mate (cap `first_mate`, #1259): the crewmate that takes what names no crewmate (Telegram plain text
    /// and photos, `crew_send`), one per crew group and one for the crewmates in no group. With `id` absent or `null` the
    /// mark comes off `group` (absent: the crewmates in no group). Owner clients only. Replies `{first_mate, group}`; a
    /// `crewmate_updated` push names the crewmate that lost the mark and the one that got it.
    CrewmateSetFirstMate {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        group: Option<String>,
    },
    /// A task for whoever takes what names no crewmate (cap `first_mate`, #1259): the first mate of `group` (absent: of the
    /// server, the crewmates in no group), or the only crewmate there is. Several crewmates and no first mate: refused with
    /// `crew.first_mate.ask` and the `choices`, nothing queued. Replies `{task, crewmate: {id, name}, first_mate}`. The other
    /// arguments are `crewmate_task`'s.
    CrewSend {
        prompt: String,
        source: String,
        #[serde(default)]
        group: Option<String>,
        #[serde(default)]
        tz: Option<String>,
        #[serde(default)]
        attachments: Vec<crate::crew::attachments::Sent>,
        #[serde(default)]
        ui: bool,
        #[serde(default)]
        dictated: bool,
        #[serde(default)]
        command_id: Option<String>,
    },
    /// A new team in a group (cap `crew_org`, #698): `name` is 1 to 40 characters, unique in the group without regard to
    /// case; at most 20 teams per group. Replies with the team `{id, group, name, mission?, created_at, members, policy}`.
    TeamCreate {
        group: String,
        name: String,
        #[serde(default)]
        mission: Option<String>,
    },
    /// Rename a team and/or change its mission (`null` takes it off); what is absent stays. Replies with the team.
    TeamUpdate {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        mission: Option<Option<String>>,
    },
    /// Delete a team that has no members (`crew.team.not_empty` otherwise), with its policy file.
    TeamDelete {
        id: String,
    },
    /// Change where a crewmate sits (cap `crew_org`): `team` (a team of the crewmate's group), `reports_to` (a crewmate of
    /// the same group) and `charter` (`{mission?, owns?, escalation?}`); what is absent stays, `null` takes it off.
    /// Replies with the crewmate as `crewmate_list` shows it. Owner clients only (`crew.org.forbidden`).
    CrewmateOrgSet {
        id: String,
        #[serde(default, deserialize_with = "present")]
        team: Option<Option<String>>,
        #[serde(default, deserialize_with = "present")]
        reports_to: Option<Option<String>>,
        #[serde(default, deserialize_with = "present")]
        charter: Option<Option<crate::crew::store::org::Charter>>,
    },
    /// Write the delegation pairs `reports_to` does not imply (cap `crew_org`): `to` is `reports` (this crewmate may hand
    /// work to each of its reports) or `manager` (this crewmate may hand work to its manager). The pairs go into the crew's
    /// `delegation` section as `allow` rules, none where a rule of the pair exists; audited with who asked. Replies
    /// `{rules: [the ids written]}`. Not available from a phone: it is a policy write.
    CrewmateOrgAllowDelegation {
        id: String,
        to: String,
    },
    /// A group's instructions (cap `group_config`, #805): `{id, text}`, `""` when it has none. The text every
    /// member's prompt starts with, before its role.
    GroupInstructions {
        id: String,
    },
    /// Replace a group's instructions (at most 10000 characters; blank removes them). They reach each member's
    /// next task, no role is touched. Replies with the group.
    GroupInstructionsSet {
        id: String,
        text: String,
    },
    /// The names of a group's secrets, sorted: `{names: [...], secrets: [{name, scope, mode, revoked, allow_print,
    /// description?, created_at?, leases}]}`. Never a value.
    GroupSecrets {
        id: String,
    },
    /// Add or replace one secret of a group (`key` is an environment variable name). A new one is `lease` (its
    /// members' agents read it one operation at a time, `crew::secrets`) unless `mode` says `env` (every member's
    /// agent gets it in its environment, unless the member has a secret of the same name); one that exists keeps its
    /// mode. `allow_print` lets an agent print the value (`atlas crew secret get`); by default it can only hand it to
    /// a process. Never returned in any reply.
    GroupSecretSet {
        id: String,
        key: String,
        value: SecretText,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        allow_print: Option<bool>,
    },
    /// Remove one secret of a group (a name it does not hold is not an error).
    GroupSecretDelete {
        id: String,
        key: String,
    },
    /// Replace what a crewmate created in the group starts from: `defaults` is `{mode?, engine?, authors?}`
    /// (`mode` is `ask`, `edits` or `bypass`; `engine` is `{kind, model?, ...}`; `authors` as a `github` automation's).
    /// A key left out is no default. Applied by `crewmate_create` with `group`, never to an existing member.
    /// Replies with the group.
    GroupDefaultsSet {
        id: String,
        defaults: crate::crew::store::group_config::GroupDefaults,
    },
    /// The organization-memory records (cap `crew_knowledge`, #699): `{records, counts: {pending, active, retracted},
    /// policy, scopes}`. Records of every scope, or of `scope` only (`crew`, `team:<id>`, `project:<url>`,
    /// `crewmate:<id>`), only those in `status` (`active`, `pending`, `retracted`) when given; what needs a decision
    /// first, then the newest. At most `limit` (default 100, 500). `scopes` lists every scope the owner can write to,
    /// with a label. A connection of a crewmate's own is refused (`crew.knowledge.forbidden`).
    KnowledgeList {
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// The owner writes a record, active at once, with no author but the owner (at most 1500 bytes of text, 200 live records
    /// in a scope: `crew.knowledge.full`). `expires`: unix seconds in the future. Replies with the record.
    KnowledgeAdd {
        scope: String,
        text: String,
        #[serde(default)]
        confidence: Option<String>,
        #[serde(default)]
        expires: Option<u64>,
    },
    /// Rewrite a record: a new `text` makes the owner its author and clears its taint; `confidence`; `expires` (`0`
    /// clears it). Replies with the record at its new `rev`.
    KnowledgeUpdate {
        id: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        confidence: Option<String>,
        #[serde(default)]
        expires: Option<u64>,
    },
    /// Decide a record: `approve` (a pending one becomes active; its taint stays), `retract` (hidden from every agent at
    /// once), `restore` (back to what it was before), `delete` (gone, text included). Replies with the record, `{}` for
    /// `delete`; `crew.knowledge.not_found` for an unknown id.
    KnowledgeDecide {
        id: String,
        action: String,
    },
    /// What an agent's record becomes per scope kind: `write` is `{crew?, team?, project?, crewmate?}` each `allow`,
    /// `review` or `deny`; `ttl_days` (1 to 365) is how long an agent's record lives. What is absent stays. Replies with
    /// the policy as `knowledge_list` shows it.
    KnowledgePolicySet {
        #[serde(default)]
        write: Option<Value>,
        #[serde(default)]
        ttl_days: Option<u64>,
    },
    CrewmateTask {
        id: String,
        prompt: String,
        source: String,
        #[serde(default)]
        tz: Option<String>,
        /// Images (`crew::attachments`): inline, or by the id of an upload (`crewmate_attachment_put`).
        #[serde(default)]
        attachments: Vec<crate::crew::attachments::Sent>,
        /// The task changes what people see: it needs the agent's own captures to be `done` (`prove_ui`).
        #[serde(default)]
        ui: bool,
        /// The prompt was (partly) dictated: the agent is told so (`crew::voice`), never shown as user text.
        #[serde(default)]
        dictated: bool,
        /// The task only looks (`crew::read_only`, #1243): hostd refuses every call that is not a read, in every mode. Sent by
        /// a client that knows the field; an older one never sends it and its tasks are as they were.
        #[serde(default)]
        read_only: bool,
        /// The finished task of this crewmate this one follows up (`Task::follow_up_of`): the new task starts from what that
        /// one left in its work tree and is told its request and its reply.
        #[serde(default)]
        follow_up_of: Option<String>,
        /// What to do when the crewmate cannot start it now: answer it at once beside the work (cap `crew_side_answer`,
        /// `crew::runner::side`). Absent: it is queued, as before.
        #[serde(default)]
        route: Option<crate::crew::store::SideAsk>,
        /// Makes a repeat of this command harmless (`crew::store::receipts`): sent again with the same id, it
        /// answers with the first result and does not act again. A fresh id per user action, the same on a retry.
        #[serde(default)]
        command_id: Option<String>,
    },
    /// One piece of an image too big for a protocol line, staged for the next `crewmate_task`
    /// that names `upload`. The last piece (`last: true`) completes it.
    CrewmateAttachmentPut {
        id: String,
        upload: String,
        /// Piece number from 0; they arrive in order.
        seq: u32,
        data_b64: String,
        #[serde(default)]
        last: bool,
    },
    /// One piece of a stored image (`name` of a task's `attachments`), at most 512 KiB raw.
    CrewmateAttachment {
        id: String,
        task: String,
        name: String,
        #[serde(default)]
        offset: u64,
        #[serde(default)]
        limit: Option<u64>,
    },
    CrewmateTasks {
        id: String,
        #[serde(default = "crate::crew::store::default_task_limit")]
        limit: usize,
    },
    CrewmateCancel {
        id: String,
        task: String,
        /// Makes a repeat of this command harmless (`crew::store::receipts`): sent again with the same id, it
        /// answers with the first result and does not act again. A fresh id per user action, the same on a retry.
        #[serde(default)]
        command_id: Option<String>,
    },
    /// Stop listing a failed task in the attention list (`crew_attention`): the owner has seen it and moves on without
    /// sending the crewmate another task. Replies `{}`; a task that is not a failed one is refused.
    CrewAttentionDismiss {
        id: String,
        task: String,
    },
    /// The owner answered the card of a task whose tool keeps being refused (`crew::refusals`): they signed in, granted or
    /// changed the rule (the count starts over), or with `skip` the task goes on without it. Replies `{}`.
    CrewTaskUnblock {
        id: String,
        task: String,
        #[serde(default)]
        skip: bool,
    },
    /// Send the message about an ended or parked task again, to everyone it is for (`crew::delivery`). Replies `{}`; the
    /// task's `deliveries` say what happened.
    CrewmateNotifyAgain {
        id: String,
        task: String,
    },
    /// A crewmate's memory: `{text, memory: {bytes, cap, over, archive_bytes}}`. With `archive`, `text` is what hostd moved
    /// out of `memory.md` so far (`memory.archive.md`, at most 1 MiB of it) instead.
    CrewmateMemory {
        id: String,
        #[serde(default)]
        archive: bool,
    },
    CrewmateMemorySet {
        id: String,
        text: String,
    },
    /// Move the oldest sections of a crewmate's `memory.md` to its archive until the file is down to 48 KiB (#1066). Owner
    /// only. Replies `{moved_bytes, moved_sections, kept_bytes, archive_bytes}`; refused with `crew.memory.busy` while a
    /// task of the crewmate runs and `crew.memory.small` when there is nothing to move.
    CrewmateMemoryArchive {
        id: String,
    },
    CrewmateRoutineSet {
        id: String,
        routines: Vec<serde_json::Value>,
    },
    PushRegister {
        token: String,
        platform: String,
        /// What the push relay issued for `token` (`POST /v1/register`); hostd presents it on every
        /// notify. Absent from an app older than relay auth: it registers but is not notified.
        #[serde(default)]
        grant: String,
        /// The phone this token belongs to, named by the Mac that relays the registration (`crew_call`
        /// stamps the real node id of the phone's connection). Honoured only from a connection that is
        /// not itself a phone: a phone's own node id always comes from its connection.
        #[serde(default)]
        node: String,
    },
    PushUnregister {
        token: String,
    },
    /// Drop every push token of phone `node`. Sent by the Mac to its crew servers when it revokes that phone
    /// (never available to a phone: `mobile::required_scope` refuses it).
    PushForget {
        node: String,
    },
    CrewTelegramSet {
        #[serde(default)]
        token: Option<String>,
    },
    /// A 6-digit code for the next `/start <code>` a chat sends: the chat becomes a channel of `member` (a member's id; absent or
    /// `owner`: the owner's). Replies `{code, member}`. Owner only; desktop only.
    CrewTelegramLink {
        #[serde(default)]
        member: Option<String>,
    },
    /// Dictation on this crew server: whether it is on, the engine in use, the cap, the effective replacements
    /// (`crew::voice`).
    CrewVoiceStatus {},
    /// Turn voice on or off, choose the engine, set the crew's own replacements. Owner only
    /// (`crew.voice.forbidden`). Replies like `crew_voice_status`.
    CrewVoiceSet {
        #[serde(default)]
        enabled: Option<bool>,
        #[serde(default)]
        engine: Option<crate::crew::voice::EngineSetting>,
        #[serde(default)]
        replacements: Option<Vec<crate::crew::voice::Replacement>>,
    },
    /// One piece of a dictation's WAV (16 kHz mono s16le), at most `crew::attachments::CHUNK` raw bytes. `upload`
    /// empty opens one; the reply names it. `last` completes it. Audio is deleted after the transcription, and
    /// after 10 minutes without a piece.
    CrewmateVoicePut {
        #[serde(default)]
        upload: String,
        piece_b64: String,
        #[serde(default)]
        last: bool,
    },
    /// Transcribe an upload for crewmate `id` (its hints; the engine of the crew). `partial` listens to the last
    /// 30 s so far and leaves the upload open; a final one needs the last piece and deletes the audio.
    CrewmateTranscribe {
        id: String,
        upload: String,
        #[serde(default)]
        language: Option<String>,
        #[serde(default)]
        partial: bool,
    },
    /// Whether Telegram is configured and how many chats are linked. Never returns the token.
    CrewTelegramStatus {},
    MobileInvite {
        url: String,
        name: String,
    },
    MobileInvites {},
    MobileInviteDismiss {
        url: String,
    },
    CrewmateTriggersSet {
        id: String,
        triggers: Vec<serde_json::Value>,
    },
    /// Run one automation of a crewmate now (cap `crew_trigger_run`), through the same start gate as a tick: replies
    /// `{task_id}`, or fails with `crew.trigger.not_found`, `crew.trigger.disabled`, `crew.trigger.held` or
    /// `crew.trigger.skipped {reason}` (the cooldown, an hourly cap, a queue limit, the budget).
    CrewmateTriggerRun {
        id: String,
        trigger: String,
    },
    /// Add or replace one secret of a crewmate: `mode`, `description` and `allow_print` as `group_secret_set`.
    CrewmateSecretSet {
        id: String,
        key: String,
        value: SecretText,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        allow_print: Option<bool>,
    },
    /// A crewmate's own secrets and the ones it also gets from its group: `{secrets: [...], inherited: [...]}`, each as
    /// `group_secrets` lists them. Never a value.
    CrewmateSecrets {
        id: String,
    },
    /// Refuse every later read of a secret (`crewmate` or `group`, one of the two) and end the leases made from it. The
    /// value stays for the owner to restore or delete. `crew.secret.unknown` for a name the owner does not hold.
    CrewSecretRevoke {
        #[serde(default)]
        crewmate: Option<String>,
        #[serde(default)]
        group: Option<String>,
        name: String,
    },
    /// Undo `crew_secret_revoke`.
    CrewSecretRestore {
        #[serde(default)]
        crewmate: Option<String>,
        #[serde(default)]
        group: Option<String>,
        name: String,
    },
    /// Move a secret between `lease` and `env` (`all: true` moves every secret of the owner, the migration of the
    /// secrets that were set before leases; `name` is then ignored).
    CrewSecretModeSet {
        #[serde(default)]
        crewmate: Option<String>,
        #[serde(default)]
        group: Option<String>,
        #[serde(default)]
        name: String,
        mode: String,
        #[serde(default)]
        all: bool,
    },
    CrewmateAnswer {
        id: String,
        ask_id: String,
        #[serde(default)]
        key: Option<String>,
        #[serde(default)]
        text: Option<String>,
        /// Makes a repeat of this command harmless (`crew::store::receipts`): sent again with the same id, it
        /// answers with the first result and does not act again. A fresh id per user action, the same on a retry.
        #[serde(default)]
        command_id: Option<String>,
    },
    /// "Raise for today" (cap `crew_budget`) with no card: every daily limit of the crewmate that is used up allows one
    /// more allowance until its day ends (`crew::budget`), and the tasks parked on a budget card go on. Replies
    /// `{raised: [{limit, from, to}]}` (`[]` when no limit is used up). Audited as `budget_raised` with the actor. Not
    /// for a `crewmate:<id>` connection. A repeat of a `command_id` answers with the first result.
    CrewmateBudgetRaise {
        id: String,
        #[serde(default)]
        command_id: Option<String>,
    },
    /// A dry run (cap `crew_dry_run`, R11): what hostd would decide for a recorded task or a timeline of events, in a scratch
    /// hub on a read-only copy of this server's configuration, with the change under test applied to the copy. It starts no
    /// process, opens no connection and writes nothing outside the scratch directory (`crew::dry_run`). `replay` is the
    /// replay file's text, or `replay_ref` (`task:<id>[:<turn>]`) names a recording of the crewmate's; `policy` is a list
    /// of `crew_policy_set` arguments (`scope`, `id`, `rules`, `budget`, ...) and `triggers` the crewmate's triggers as a
    /// whole, both applied to the copy only; `events` is `[{at, kind?, trigger?, text?, key?, repo?}]` (left out, one task
    /// starts now as `origin` says: `owner`, `automatic`, `stranger` or `delegated`, read-only when `read_only` is true). Replies with the report: its `steps`
    /// say, per event and per tool call, what the gate and the approval path decide and why. Not for a `crewmate:<id>`
    /// connection. Audited as `dry_run`.
    CrewDryRun {
        crewmate: String,
        #[serde(default)]
        replay: Option<String>,
        #[serde(default)]
        replay_ref: Option<String>,
        #[serde(default)]
        policy: Vec<serde_json::Value>,
        #[serde(default)]
        triggers: Option<Vec<serde_json::Value>>,
        #[serde(default)]
        events: Vec<serde_json::Value>,
        #[serde(default)]
        origin: Option<String>,
        #[serde(default)]
        prompt: Option<String>,
        /// The one task is read-only (`crew::read_only`): the report lists the calls hostd refuses it, as `deny` by the rule
        /// `read_only`.
        #[serde(default)]
        read_only: bool,
    },
    /// The recordings of a crewmate (cap `crew_dry_run`): `{recording: {enabled, keep}, replays: [{ref, file, bytes, modified}]}`,
    /// newest first. Names and sizes only.
    CrewReplays {
        crewmate: String,
    },
    /// Turn the recording of a crewmate's headless turns on or off (cap `crew_dry_run`, `recording.json`; `keep` is how many
    /// files stay, 1 to 200, default 20). Owner only, and not from a phone. Audited as `config_changed {field: "recording"}`.
    CrewmateRecordingSet {
        id: String,
        enabled: bool,
        #[serde(default)]
        keep: Option<usize>,
    },
    CrewmateUsage {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        since: Option<u64>,
    },
    /// The crewmate's append-only audit, newest first: `{entries: [{seq, ts, kind, ...}]}`. `since` is unix
    /// seconds, `kind` one of `tool_call`, `approval_asked`, `approval_decision`, `task_queued`, `task_started`,
    /// `task_finished`, `config_changed`, `secret_set`. Secret values never appear in it.
    CrewmateAudit {
        id: String,
        #[serde(default)]
        since: Option<u64>,
        #[serde(default = "crate::crew::audit::default_limit")]
        limit: usize,
        #[serde(default)]
        kind: Option<String>,
    },
    /// The crew-wide audit (crewmate created/deleted, crew paused/resumed), same shape as `crewmate_audit`.
    CrewAudit {
        #[serde(default)]
        since: Option<u64>,
        #[serde(default = "crate::crew::audit::default_limit")]
        limit: usize,
        #[serde(default)]
        kind: Option<String>,
    },
    /// The hash chain of the audit logs, checked (cap `crew_audit_chain`, R14): `{logs: [{log, name, report}], isolated,
    /// keys_exposed}`. `id` names one crewmate; none checks the crew-wide log, the phones' and every crewmate's.
    /// `archives` reads the compressed files too.
    CrewAuditVerify {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        archives: bool,
    },
    /// The heads of the named logs (`crew`, `mobile`, `crewmate:<id>`; none means `crew`) signed by the server, and the
    /// status of each `pins` entry a client remembered (`{log, seq, hash}`): `{heads: [{log, seq, hash, ts, key_id,
    /// sig}], pins: [{log, seq, status, proof: null | {lines, truncated}}]}`: `proof` is the raw lines from the pinned `seq` to
    /// the head, for the client to check by itself.
    CrewAuditHead {
        #[serde(default)]
        logs: Vec<String>,
        #[serde(default)]
        pins: Vec<atlas_core::audit_chain::Pin>,
        /// Every log's head, in one call.
        #[serde(default)]
        all: bool,
    },
    /// The owner accepted a history that no longer matched a pin they held (`log`, the pinned `seq` and `hash`, and the
    /// head they accepted): one durable `audit_history_accepted` line in the crew-wide audit; with `key_id`, an
    /// `audit_key_accepted` line for the key the owner accepted. Owner connections only.
    CrewAuditAccept {
        #[serde(default)]
        log: String,
        #[serde(default)]
        seq: u64,
        #[serde(default)]
        hash: String,
        #[serde(default)]
        new_seq: u64,
        #[serde(default)]
        new_hash: String,
        /// The signing key the owner accepted instead of a history (`audit_key_accepted`): the other fields are not used.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_id: Option<String>,
        /// `contradicted`: the owner accepts that the crew log carries `crewmate_deleted` lines (`lines`) for crewmates
        /// whose logs are still there; the other fields are not used. One call takes the whole list a person confirmed
        /// (at most [`MAX_ACCEPTED_LINES`]) and counts once against the accepts a minute: it answers `{refused:
        /// [{index, error}]}` for the lines it did not record.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<AcceptedLine>,
    },
    /// The public half of the server's audit key: `{key_id, public, created_at, retired, keys_exposed}`.
    CrewAuditKey {},
    EngineLimits {},
    /// `gh auth status` without secrets. snake_case of `GitHub` would be wrong.
    #[serde(rename = "crew_github_status")]
    CrewGithubStatus {},
    /// Ensure gh installed, start `gh auth login --web`, return device code+URL.
    #[serde(rename = "crew_github_login_start")]
    CrewGithubLoginStart {
        /// Also ask to change workflow files (`--scopes workflow`). Off unless the person chose it.
        #[serde(default)]
        workflows: bool,
    },
    /// Poll running login: pending/done/error. On done configures git.
    #[serde(rename = "crew_github_login_poll")]
    CrewGithubLoginPoll {},
    /// Stop the login `crew_github_login_start` began: its `gh` child is killed. Nothing in progress is not an error.
    #[serde(rename = "crew_github_login_cancel")]
    CrewGithubLoginCancel {},
    /// `gh auth logout` and remove setup-git/insteadOf config.
    #[serde(rename = "crew_github_logout")]
    CrewGithubLogout {},
    /// Answer a waiting-action task (provide_secret, input, choose, sign_in_engine).
    #[serde(rename = "crewmate_action_answer")]
    CrewmateActionAnswer {
        id: String,
        task: String,
        /// For provide_secret: the secret value (written to crewmate secrets, never stored in task).
        /// For other kinds: the user's response text or chosen option.
        value: String,
        /// New images that go with a `retry` of a `refused` / `prove_ui` card (the owner's marked
        /// screenshot), uploaded like a task's (`crewmate_attachment_put`). Any other answer refuses them.
        #[serde(default)]
        attachments: Vec<crate::crew::attachments::Sent>,
        /// Makes a repeat of this command harmless (`crew::store::receipts`): sent again with the same id, it
        /// answers with the first result and does not act again. A fresh id per user action, the same on a retry.
        #[serde(default)]
        command_id: Option<String>,
    },
    /// Answer a waiting `choose` card with what was heard (#648): `{verdict: choice|needs_tap|unclear, choice?}`.
    #[serde(rename = "crewmate_action_answer_voice")]
    CrewmateActionAnswerVoice {
        id: String,
        task: String,
        transcript: String,
        #[serde(default)]
        lang: Option<String>,
    },
    /// If gh is already logged in, wake any connect_github waiters immediately.
    #[serde(rename = "crew_github_connect_resume")]
    CrewGithubConnectResume {},
    /// The manifest to POST to GitHub to create this crew server's GitHub App, and where to POST it (owner only).
    #[serde(rename = "crew_github_app_manifest")]
    CrewGithubAppManifest {
        /// `user` or `org`.
        owner_kind: String,
        /// The organization's login, for `owner_kind: "org"`.
        #[serde(default)]
        org: Option<String>,
        /// Also ask for the Workflows permission (edit `.github/workflows`). Off by default.
        #[serde(default)]
        workflows: bool,
        /// The server's name, for the app's name (`atlas-crew-<server>`); this machine's host name when absent.
        #[serde(default)]
        server_name: Option<String>,
    },
    /// Exchange the one-time `code` GitHub redirected back with for the app's credentials, kept on this server only.
    #[serde(rename = "crew_github_app_convert")]
    CrewGithubAppConvert {
        code: String,
    },
    /// The app (never its key) and the installations that can reach it, or `{app: null}`.
    #[serde(rename = "crew_github_app_status")]
    CrewGithubAppStatus {},
    /// Delete the stored app key.
    #[serde(rename = "crew_github_app_remove")]
    CrewGithubAppRemove {},
    /// The kill switch: cancel every running crewmate task, hold every queue, stop automations.
    #[serde(rename = "crew_pause")]
    CrewPause {},
    /// Undo `crew_pause`: queues start again.
    #[serde(rename = "crew_resume")]
    CrewResume {},
    /// The shared Rust toolchains of this crew server and what its projects pin that they lack (`crew::toolchain`):
    /// `{isolated, rustup_home, proxies, toolchains: [{name, components}], projects: [{file, channel, components, targets,
    /// missing, met, fix}]}`. Read-only.
    /// This computer hosts crewmates from now on (`crew::place`); a person's own request, idempotent. Replies
    /// `{always_on}`.
    #[serde(rename = "crew_host_start")]
    CrewHostStart {},
    #[serde(rename = "crew_toolchain_status")]
    CrewToolchainStatus {},
    /// `atlas crew toolchain sync` tells hostd what it installed, for the audit line `toolchain_synced`. Owner only.
    #[serde(rename = "crew_toolchain_record")]
    CrewToolchainRecord {
        channel: String,
        #[serde(default)]
        components: Vec<String>,
        #[serde(default)]
        targets: Vec<String>,
    },
    /// Read crew-level reply-summary settings.
    #[serde(rename = "crew_settings_get")]
    CrewSettingsGet {},
    /// The server's CPU, disk and heavy-job defaults and what this machine can apply (cap `crew_resources`, #710):
    /// `{defaults, applies: {cpu, io, heavy}, heavy_hold_minutes}`.
    #[serde(rename = "crew_resources_get")]
    CrewResourcesGet {},
    /// Change the server's defaults (same values as `crewmate_limits_set`, with the `agent_` names); replies like
    /// `crew_resources_get`. Not for a `crewmate:<id>` connection.
    #[serde(rename = "crew_resources_set")]
    CrewResourcesSet {
        #[serde(default)]
        agent_cpu_max_pct: Option<u32>,
        #[serde(default)]
        agent_io_read_bps_max: Option<u64>,
        #[serde(default)]
        agent_io_write_bps_max: Option<u64>,
        #[serde(default)]
        agent_heavy_hold_minutes: Option<i64>,
    },
    /// What one crewmate may use and has used (cap `crew_resources`, #710): `{limits, now, applies}`.
    #[serde(rename = "crewmate_resources")]
    CrewmateResources {
        id: String,
    },
    /// What needs a person across every crewmate (cap `crew_run_events`, #696): `{entries: [{id, kind, crewmate_id,
    /// crewmate_name, task_id, since, age_s, answer, ...}]}`, oldest first (`kind`: `approval`, `question`, `card`,
    /// `budget`, `failed`). An entry never carries what a held call is for. Read-only: an entry is gone once its
    /// answer was given, and a `crew_attention {count}` push says when the list changed.
    #[serde(rename = "crew_attention")]
    CrewAttention {},
    /// The open pull requests of the crew's finished tasks, read from GitHub now (cap `crew_prs`, #1236): `{prs: [{url,
    /// repo, number, title, head, base, crewmate_id, crewmate_name, task_id, gate, checks?, ready, blocker?, can_merge}]}`,
    /// oldest first, a stacked one after its base. `blocker` is `{code, detail}`; `can_merge` is false where no GitHub App
    /// installation covers the repository. Phone scope `read`.
    #[serde(rename = "crew_prs_ready")]
    CrewPrsReady {},
    /// The owner's press (cap `crew_prs`, #1236): merge (or enqueue) each pull request at the head commit the owner was
    /// shown, in the order given: `{results: [{url, outcome: merged|queued|would_merge|blocked, code?, detail?, head?,
    /// method?}], dry_run}`. A head that moved is not merged; one that is blocked does not stop the next. `dry_run` reads
    /// everything and writes nothing. Owner only, never a `crewmate:<id>` connection. Phone scope `approve`.
    #[serde(rename = "crew_prs_merge")]
    CrewPrsMerge {
        prs: Vec<PrAt>,
        #[serde(default)]
        dry_run: bool,
    },
    /// Watch one pull request, or stop (cap `crew_prs`, #1247): a failed check or a review comment on it starts a task of
    /// `crewmate`, until it is merged or closed. The watch is a GitHub automation of that pull request alone. Replies
    /// `{watching}`.
    #[serde(rename = "crewmate_pr_watch")]
    CrewmatePrWatch {
        crewmate: String,
        repo: String,
        number: u64,
        enabled: bool,
    },
    /// What a crewmate may use (cap `crew_capabilities`, #704): `{builtin, servers, grants, errors, effective?}`.
    /// `builtin` is every tool of hostd's own MCP server, `servers` the registered external servers' definitions (never a
    /// secret: a definition holds none), `grants` every grants file by scope, `errors` the files that cannot be used, and,
    /// with `crewmate`, `effective`: what that crewmate has and which scope decided. Phone scope `read`.
    #[serde(rename = "capability_list")]
    CapabilityList {
        #[serde(default)]
        crewmate: Option<String>,
    },
    /// Merge entries into one grants file by entry `id` and drop the ids in `remove` (`scope` is `crew`, `project` with
    /// `id` = the project key, or `team` with `id` = the team id). Owner clients on a computer only: refused for
    /// `crewmate:<id>` and for a phone. Audited as `capability_changed`; replies `{scope, id?, file}`.
    #[serde(rename = "capability_set")]
    CapabilitySet {
        scope: String,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        set: Option<Vec<serde_json::Value>>,
        #[serde(default)]
        remove: Option<Vec<String>>,
        /// Replace a grants file that cannot be read (after a rollback or a bad edit) with what `set` carries: its old
        /// text is kept beside it. Without it such a file is refused, so one entry never drops every deny it held.
        /// Computers only (refused for a phone).
        #[serde(default)]
        replace: Option<bool>,
    },
    /// [`HostCmd::CapabilitySet`] for crewmate `id`'s own file; the one grant a phone may change (`act`). Replies with
    /// the crewmate's file and its `effective` view.
    #[serde(rename = "crewmate_capability_set")]
    CrewmateCapabilitySet {
        id: String,
        #[serde(default)]
        set: Option<Vec<serde_json::Value>>,
        #[serde(default)]
        remove: Option<Vec<String>>,
        /// As [`HostCmd::CapabilitySet`]'s `replace`; refused for a phone.
        #[serde(default)]
        replace: Option<bool>,
    },
    /// Add or replace one external MCP server's definition (`crew::capability::server`). Owner clients on a computer
    /// only. Replies with the definition as stored and its `warnings`.
    #[serde(rename = "capability_server_set")]
    CapabilityServerSet {
        definition: serde_json::Value,
    },
    /// Delete a server's definition; grants that name it stay and read as absent. Owner clients on a computer only.
    #[serde(rename = "capability_server_delete")]
    CapabilityServerDelete {
        name: String,
    },
    /// The `crew_run` events of a task after `seq`, as they were pushed (cap `crew_run_events`, #696): `{events,
    /// last_seq, more}`. At most `limit` (default 200, never more than 500); `more` says there are others after them.
    /// A task the crewmate does not have is an error.
    #[serde(rename = "crew_run_since")]
    CrewRunSince {
        id: String,
        task: String,
        #[serde(default)]
        seq: u64,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// What a crew did in `[since, until)` (unix seconds; `until` defaults to now; at most 400 days), from what hostd
    /// recorded and nothing else (cap `crew_value`, #701, `crew::digest`): the value report as JSON. `scope` is `crew`
    /// (default), `group` or `crewmate` with `id` (`team` once teams exist: `hostd.invalid_argument` with `field: "scope"`
    /// and `reason: "unsupported"`). A figure the records do not hold is left out of the reply, never `0`; the reply
    /// names what it never claims in `not_measured`. `lookup` (default: the digest configuration's) asks GitHub, through
    /// the crew's GitHub App token, what became of the pull requests the tasks opened. Refused for `crewmate:<id>`.
    #[serde(rename = "crew_value")]
    CrewValue {
        since: u64,
        #[serde(default)]
        until: Option<u64>,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        lookup: Option<bool>,
    },
    /// The digests configured (cap `crew_value`): `{digests: [{id, name?, cron, tz?, scope, enabled, next_fire?,
    /// last_period_end?}], lookup, error?}`. `error` says why `digests/config.json` cannot be used (nothing is sent then).
    #[serde(rename = "crew_digest_get")]
    CrewDigestGet {},
    /// Replace the digests and/or the lookup switch (cap `crew_value`); checked as a whole, `hostd.invalid_argument`
    /// with `field: "digests"` when it does not check. A digest begins at the moment it is enabled. Owner clients only:
    /// refused for `crewmate:<id>` and for a phone. Replies as `crew_digest_get`.
    #[serde(rename = "crew_digest_set")]
    CrewDigestSet {
        #[serde(default)]
        digests: Option<Vec<serde_json::Value>>,
        #[serde(default)]
        lookup: Option<bool>,
    },
    /// The digests that were made (cap `crew_value`), newest first: `{entries: [{id, until, sent, reason?, report}]}`.
    /// `before` is a period end (unix seconds) to page from.
    #[serde(rename = "crew_digest_list")]
    CrewDigestList {
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        before: Option<u64>,
    },
    /// What hostd holds of a running task's reply as it is written, from a message and the characters of it the client
    /// has (cap `crew_stream`, #709): `{messages: [{message_id, start, text, ended, truncated}], settled, more}`. At most
    /// 64 KiB; `more` says to ask again from the end of the last message. `settled`: the task is over, read the task. A
    /// `from` that names a message hostd no longer holds returns everything it holds. A task the crewmate does not have
    /// is an error.
    #[serde(rename = "crew_text_since")]
    CrewTextSince {
        id: String,
        task: String,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        offset: usize,
    },
    /// What changed on a crew server after a cursor (cap `crew_sync`, #709): `{state, cursor, ...}`. `state` is
    /// `unchanged` (nothing), `delta` (`crewmates`: the changed rows as `crewmate_list` makes them, `removed`: ids gone,
    /// `tasks`: the changed tasks of the `watch`ed crewmates, whole, `tasks_changed`: crewmates whose other tasks changed,
    /// `groups`: ids, `crew`: `{paused}` when the kill switch or policy changed, `more`: ask again from `cursor`) or
    /// `snapshot` (read `crewmate_list` and `crewmate_tasks` as before and keep `cursor`; `reason`: `first`, `epoch` after
    /// a restart, `floor` when the cursor is older than what hostd keeps). `since` is the `cursor` of an earlier answer;
    /// `watch` at most 8 crewmates; `limit` the changed objects a page names (default 200, at most 500).
    #[serde(rename = "crew_sync")]
    CrewSync {
        #[serde(default)]
        since: Option<String>,
        #[serde(default)]
        watch: Vec<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// The remote AG-UI agent of a crewmate whose engine is `agui` (cap `agui`, #706): `{configured, url?, host?, auth?,
    /// tools?, max_history_bytes?, state_bytes?, idle_secs?, status?: {at, ok, code, message?}, error?}`. Never the
    /// credential: `auth` names the crewmate secret it is read from.
    #[serde(rename = "crew_agui_engine_get")]
    CrewAguiEngineGet {
        id: String,
    },
    /// Set where a crewmate's AG-UI agent is (cap `agui`, #706): `url` (https, or http for a loopback host), `auth`
    /// (`{header, scheme?, secret}`: the name of a crewmate secret, never its value; `null` takes it off), `tools`
    /// (`atlas` or `none`) and the bounds. Left out, a field stays as it is. The owner's computer only: a phone
    /// cannot choose where a crewmate's prompts go.
    #[serde(rename = "crew_agui_engine_set")]
    CrewAguiEngineSet {
        id: String,
        url: String,
        #[serde(default)]
        auth: Option<Value>,
        #[serde(default)]
        tools: Option<String>,
        #[serde(default)]
        max_history_bytes: Option<usize>,
        #[serde(default)]
        state_bytes: Option<usize>,
        #[serde(default)]
        idle_secs: Option<u64>,
    },
    /// The outbound AG-UI endpoint (cap `agui`, #707): `{listener: {enabled, bind, port, cors_origins, running, addr?,
    /// error?}, tokens: [{id, name, prefix, scopes, crewmates, trusted, created_at, expires_at?, last_used?, revoked}]}`.
    /// Never a token's secret or its hash.
    #[serde(rename = "crew_agui_get")]
    CrewAguiGet {},
    /// Turn the endpoint on or off and say where it listens (cap `agui`, #707): `enabled`, `bind` (an IP address, default
    /// `127.0.0.1`), `port` (default 4780), `cors_origins`. Left out, a field stays. The owner's computer only. Replies
    /// as `crew_agui_get`.
    #[serde(rename = "crew_agui_set")]
    CrewAguiSet {
        #[serde(default)]
        enabled: Option<bool>,
        #[serde(default)]
        bind: Option<String>,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        cors_origins: Option<Vec<String>>,
        /// Say that the endpoint may listen on an address that is not this computer: it speaks plain HTTP, so every
        /// token crosses the network in the clear unless an HTTPS proxy is in front of it. Off by default.
        #[serde(default)]
        allow_remote: Option<bool>,
    },
    /// Mint a token for the endpoint (cap `agui`, #707): `{token: {...}, secret}`. The secret is shown once and never
    /// stored. `scopes`: `read`, `act`; `crewmates`: ids or `["*"]`; `trusted`: its runs are the owner's own automation
    /// (else every call of a run it starts is held). `end_users` (#1317): the token is an app's, and every request names the
    /// person it is for (`end_user: {id, name}`), who has a thread, limits (`end_user_streams`, default 2, and
    /// `end_user_runs` an hour, default 10, inside the token's) and cards of their own; their runs are always a stranger's
    /// and read-only, whatever `trusted` says. The owner's computer only.
    #[serde(rename = "crew_agui_token_create")]
    CrewAguiTokenCreate {
        name: String,
        scopes: Vec<String>,
        crewmates: Vec<String>,
        #[serde(default)]
        trusted: bool,
        #[serde(default)]
        end_users: bool,
        #[serde(default)]
        end_user_streams: Option<usize>,
        #[serde(default)]
        end_user_runs: Option<usize>,
        #[serde(default)]
        expires_in_days: Option<u64>,
    },
    /// Revoke a token (cap `agui`, #707): its open streams end at once. `{revoked: bool}`.
    #[serde(rename = "crew_agui_token_revoke")]
    CrewAguiTokenRevoke {
        id: String,
    },
    /// The pushes this connection wants besides what every client gets (cap `crew_run_events`, #696): `caps` lists
    /// them (`crew_run_events`); a name this hostd does not know is left out of the reply `{caps}`.
    #[serde(rename = "push_wants")]
    PushWants {
        #[serde(default)]
        caps: Vec<String>,
    },
    /// The policy rules hostd enforces in front of the permission mode (cap `crew_policy`, #681), owner clients only
    /// (a `crewmate:<id>` connection is refused). `scope` is `crew` (the default), `project` (`id`: the project key,
    /// `github.com/<owner>/<repo>`) or `crewmate` (`id`: the crewmate). Replies `{scope, id?, version, rules,
    /// defaults, error?, files}`: the rules of that file as stored (`[]` when it has none), the shipped `defaults`
    /// (code, not a file), `error` when the file cannot be read (every call then waits for the owner), and the
    /// `files` that exist: `[{scope, id?, error?}]`. The format is in `crew::policy::rule`, docs/crew.md "Policy".
    CrewPolicyGet {
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        id: Option<String>,
    },
    /// Replace the rules of one policy file with `rules` (checked as a whole: nothing is written when one rule is
    /// wrong, `hostd.invalid_argument` with `field: "rules"`). Owner clients only: refused for `crewmate:<id>` and
    /// for a phone. Audited as `config_changed {field: "policy", scope, id?, rule_ids, added, removed, changed, by}`;
    /// calls waiting for a person are decided again at once. A valid write repairs an unreadable file. Replies as
    /// `crew_policy_get` does.
    ///
    /// `notify` (cap `crew_notify`, crew scope only: `hostd.invalid_argument` for another scope) is the section of the
    /// crew's file that says who hears what (`crew::notify::policy`); left out, it stays as it is, `{}` goes back to
    /// the defaults. `crew_policy_get` replies with it as `notify` (`{}` when the file has none).
    ///
    /// `allow_unattended_engines` (cap `unattended_engines`, crew scope only: `hostd.invalid_argument` for another
    /// scope) says whether tasks that are not the owner's may run on an engine that cannot ask; left out, it stays as
    /// it is. `crew_policy_get` replies with it as `allow_unattended_engines` (`false` for the other scopes). With only
    /// that argument, `notify` or `grant_ttl_minutes` (no `rules`) the file keeps its rules.
    CrewPolicySet {
        scope: String,
        #[serde(default)]
        id: Option<String>,
        /// Left out (with `notify`, `allow_unattended_engines`, `grant_ttl_minutes`, `egress` or `capture_sandbox` given), the
        /// file keeps the rules it has.
        #[serde(default)]
        rules: Option<Vec<serde_json::Value>>,
        #[serde(default)]
        notify: Option<serde_json::Value>,
        /// What the crew or one crewmate may spend (cap `crew_budget`; the crew's and a crewmate's file, not a project's:
        /// `hostd.invalid_argument` for another scope, and for `tz` in a crewmate's): `{tokens_per_day?, usd_per_day?,
        /// wall_minutes_per_task?, tasks_per_day?, tz?}`, see `crew::budget`. Left out, it stays as it is, `{}` removes
        /// it. `crew_policy_get` replies with it as `budget` (`{}` when the file has none).
        #[serde(default)]
        budget: Option<serde_json::Value>,
        /// Who may delegate to whom (cap `crew_delegation`; the crew's file only, `hostd.invalid_argument` for another scope):
        /// `{rules: [{id, from, to, effect, reason?}], max_per_hour?}`, `from` and `to` crewmate ids or `*`, `effect` `allow`,
        /// `hold` or `deny`, see `crew::delegation`. Left out, it stays as it is, `{}` removes it (every delegation is then
        /// held for the owner). `crew_policy_get` replies with it as `delegation` (`{}` when the file has none).
        #[serde(default)]
        delegation: Option<serde_json::Value>,
        #[serde(default)]
        allow_unattended_engines: Option<bool>,
        /// How long "allow for this task" lasts, in minutes (1 to 1440; the crew's file only). Left out, the file keeps
        /// what it has (30 when it has nothing).
        #[serde(default)]
        grant_ttl_minutes: Option<u32>,
        /// What a crewmate may reach on the network (cap `crew_egress`, `scope: "crewmate"` only: `hostd.invalid_argument`
        /// for another): `{ssh?: "deny" | "allow", deny_hosts?: [name | address | cidr], allow_ports?: [port]}`. Left
        /// out, the file keeps the section it has; `null` removes it. Hostd applies it at once and records
        /// `egress_applied {ssh, hosts: {name: [addresses]}, ports, unresolved, why}` in the audit; the reply adds
        /// `egress` (the stored section or `null`), `egress_effective` (what is applied for this crewmate, the default
        /// for `ssh` filled in: denied while the crewmate has an enabled automatic trigger) and `egress_applied`
        /// (what the server's firewall took) or `egress_error`. `crew_policy_get` replies with the first two.
        #[serde(default, deserialize_with = "present")]
        egress: Option<Option<serde_json::Value>>,
        /// `required` | `preferred` (crew scope only; cap `crew_egress`): `required` refuses a `capture`/`locate`/`ui_gate`
        /// whose Chromium could not start in its own sandbox; `preferred` (the default) lets it run without and audits
        /// `capture_sandbox`. Left out, it stays as it is; `crew_policy_get` replies with it for the crew scope.
        #[serde(default)]
        capture_sandbox: Option<String>,
        /// How a held call waits (cap `durable_approvals`; stored in `policy/approvals.json`; the crew scope only, `hostd.invalid_argument` for another):
        /// `{hold?: "suspend" | "live", suspend_after_s?: 0 to 1800, expires_hours?: 1 to 336}`. `suspend` (the default) ends
        /// the run of a headless engine at a held call after `suspend_after_s` seconds (120; at once when nobody can answer)
        /// and continues its session after the answer, until `expires_hours` (72) pass; `live` keeps the old wait of 30
        /// minutes with the agent running. Left out, it stays as it is, `{}` goes back to the defaults.
        /// `crew_policy_get` replies with it as `approvals` (`{}` when the file has none).
        #[serde(default)]
        approvals: Option<serde_json::Value>,
    },
    /// Write crew-level reply-summary settings.
    #[serde(rename = "crew_settings_set")]
    CrewSettingsSet {
        /// Absent leaves it as it is: a client that changes one control sends only that field.
        #[serde(default)]
        short_replies: Option<bool>,
        /// `None` = absent, left as it is; `Some(None)` (`null`) or `""` = clear (the default model); `Some(Some(m))` = set.
        #[serde(default, deserialize_with = "present")]
        short_replies_model: Option<Option<String>>,
        /// Agents the server runs at once (at least 1); absent leaves it as it is.
        #[serde(default)]
        max_agents: Option<usize>,
        /// Bytes one agent may use before it is killed alone (at least 64 MiB); absent leaves it as it
        /// is, `0` goes back to the computed default.
        #[serde(default)]
        agent_memory_max: Option<u64>,
        /// Bytes every heavy job (the `gate` tool's runs) may use together before the kernel kills the gate (at least
        /// 64 MiB); absent leaves it as it is, `0` goes back to the computed default.
        #[serde(default)]
        heavy_memory_max: Option<u64>,
        /// The mode new crewmates start in (`ask`, `edits`, `bypass`); absent leaves it as it is.
        #[serde(default)]
        default_approval: Option<String>,
        /// Whether any crewmate may use Bypass; absent leaves it as it is. Turning it off takes every
        /// crewmate out of Bypass (back to Ask).
        #[serde(default)]
        allow_bypass: Option<bool>,
        /// The public `https://` URL GitHub reaches this server at (your reverse proxy or tunnel to the hook server;
        /// Atlas never exposes it itself): the GitHub App's webhook posts to `<url>/github/webhook`. Absent leaves
        /// it as it is, an empty string turns webhooks off.
        #[serde(default)]
        public_url: Option<String>,
        /// Refusals of one kind before a task is told to stop and the owner to unblock it (default 3); 0 turns it off.
        #[serde(default)]
        refusal_limit: Option<u32>,
        /// Automations (schedule, interval, GitHub events) do not start while the account they would run on has a plan
        /// window above this percentage (1 to 99); `0` turns the rule off, absent leaves it as it is.
        #[serde(default)]
        plan_hold_pct: Option<u8>,
    },
    /// How much of each engine account's plan is used (`crew::plan_usage`): `{readings: [{engine, account, label, crewmate?,
    /// crewmates, state: ok | stale | not_available, reason?, read_at?, windows: [{name, window_mins, used_pct, resets_at?,
    /// provider?}]}], hold_pct}`. Cached; an account never read is read now, `refresh` reads every one not read in the last
    /// minute. Reading never starts a model turn.
    #[serde(rename = "crew_plan_usage")]
    CrewPlanUsage {
        #[serde(default)]
        refresh: bool,
    },
    /// A terminal that runs only `engine`'s login command as the crew user (`crew::engine_login`); the reply is
    /// `{engine, pty}` and the phone attaches with its terminal screen. `engine` is one of `claude`, `codex`,
    /// `omp`, `opencode`; anything else is refused. With `crewmate` (a server where crewmates run as their own
    /// Linux users) it runs as that crewmate, whose sign-in it is; never a fallback to the crew user.
    ///
    /// With `account` (an id of `crew_engine_status`' `accounts`; absent or `default` is the sign-in the crew user had) the sign-in
    /// lands in that account's own directory (`crew::engine_accounts`, claude and codex). An API key account has none:
    /// the request is refused.
    #[serde(rename = "crew_engine_login")]
    CrewEngineLogin {
        engine: String,
        #[serde(default)]
        crewmate: Option<String>,
        #[serde(default)]
        account: Option<String>,
    },
    /// Add an account of `engine` (`claude` or `codex`) called `label` (1 to 40 characters, unique for the engine): a
    /// subscription account, signed in afterwards with `crew_engine_login {account}`, or with `api_key` an API key account.
    /// The key is checked with the provider before it is kept (`crew.engine_account.key_refused` when it is not accepted)
    /// and is never returned, logged or audited. Replies `{account: {id, label, kind, state, ...}}`. Owner only.
    #[serde(rename = "crew_engine_account_add")]
    CrewEngineAccountAdd {
        engine: String,
        label: String,
        #[serde(default)]
        api_key: Option<SecretText>,
    },
    /// Sign an account out and forget it: its folder (the key, the CLI's sign-in) is deleted and every crewmate's list drops it.
    /// Replies `{id, engine}`. Owner only.
    #[serde(rename = "crew_engine_account_remove")]
    CrewEngineAccountRemove {
        account: String,
    },
    /// Per engine `signed_in` / `needs_signin` / `not_installed` / `unknown`; `refresh` runs each engine's own
    /// status command, without it the last answer (and what failed tasks reported) comes back at once.
    /// With `crewmate` it is that crewmate's own sign-in (its Linux user's), see `crew_engine_login`.
    /// With `engine` only that engine's row is checked and returned (a client that cares about one does not wait for
    /// the slowest of the four).
    ///
    /// Each engine's row also has `accounts_supported` and, for an engine that takes accounts (claude, codex), `accounts`: one
    /// `{id, label, kind: subscription | api_key, default, state, reason?, hold?: {until, known, code}}` per account, the
    /// default sign-in first; the row's own `state` is the default sign-in's. With `engine` and `account` only that account is
    /// checked and its answer is the row's `state`.
    #[serde(rename = "crew_engine_status")]
    CrewEngineStatus {
        #[serde(default)]
        refresh: bool,
        #[serde(default)]
        crewmate: Option<String>,
        #[serde(default)]
        engine: Option<String>,
        #[serde(default)]
        account: Option<String>,
    },
    /// One turn of recruiting a crewmate, spoken by the crewmate being recruited (`crew::recruit`): `agent`'s engine
    /// reads the conversation (`history`, oldest first, the last line the person's new message), what is settled
    /// (`draft`) and what the screen asks now (`asking`: `role`, `name`, `look`, `project` or `free`), and answers
    /// `{say, name?, role?, engine, model}` in `locale`. `look` is the screen showing looks to pick: the crewmate may
    /// comment on them, never asks for one. The client validates every field it takes.
    #[serde(rename = "crew_recruit_turn")]
    CrewRecruitTurn {
        agent: String,
        locale: String,
        asking: String,
        #[serde(default)]
        draft: RecruitDraft,
        history: Vec<RecruitLine>,
    },
    /// The people of this crew server (cap `crew_members`, #1254): `{active, me, members: [{id, name, role, github?, created_at,
    /// invited_by?, last_active?, devices: [{node_id, name, paired_at, connected, kind?, last_seen?}]}], former: [{id, name,
    /// role, removed_at}], roles: [{role, can, cannot}], abilities: [{id, min_role}]}`, the owner first. `me` is the id of who
    /// asked. `active` is whether any member is on record; `roles` and `abilities` are the one table hostd enforces
    /// (`crew::members::roles`). Any member may read it (#1314): the owner sees every device, a member the people and only
    /// their own devices. `former` names the people removed, for a record that still carries their id.
    MemberList {},
    /// Add a member: `name` (1 to 64 characters), `role` (`operator` or `viewer`; a crew has one owner) and the GitHub account
    /// they linked (`github: {login, id}`), whose noreply address credits them on a pull request. Replies `{member}`. They
    /// reach the crew once a paired device is given to them (`member_assign`). Owner only.
    MemberAdd {
        name: String,
        role: String,
        #[serde(default)]
        github: Option<crate::crew::store::GithubUser>,
    },
    /// Change a member: what is absent stays, `github: null` unlinks the account. A role change resets the scopes of their
    /// devices to the role's ceiling and applies to their next request. The owner's role cannot change
    /// (`crew.member.owner_fixed`); their name and GitHub account can. Replies `{member}`. Owner only.
    MemberSet {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        role: Option<String>,
        #[serde(default, deserialize_with = "present")]
        github: Option<Option<crate::crew::store::GithubUser>>,
    },
    /// Remove a member: their devices are revoked at once (a connection of theirs is closed, a push token dropped) and what
    /// they did stays in the audit under their id. Replies `{removed, devices}`. Owner only.
    MemberRemove {
        id: String,
    },
    /// Give the paired device `node_id` to member `id` (`owner` gives it back to the owner): it is decided by that member's
    /// role from its next request, and its scopes become the role's ceiling. Replies `{member}`. Owner only.
    MemberAssign {
        id: String,
        node_id: String,
    },
    /// Leave this crew server (cap `crew_people`, #1314): the caller's own member record is removed and every device of theirs is
    /// revoked at once, the one the request came on included (the connection ends before any answer is read; the reply is
    /// `{removed, devices}`). What they did stays in the audit and in the tasks under their id. The owner cannot
    /// (`crew.member.owner_fixed`: a crew has one owner). Any member.
    MemberLeave {},
    /// Revoke a device of a member (cap `crew_people`, #1314): the owner's own and anyone's, a member's only their own
    /// (`crew.member.forbidden` otherwise). Replies `{revoked}`. Revoking only narrows trust, so a viewer may.
    MemberDeviceRevoke {
        node_id: String,
    },
    /// Say which crewmate's chat this connection has open (`null`: none) and whether the person is typing in it (cap
    /// `crew_presence`, #1316). Repeat it every few seconds while the chat is open (`crew::presence::HEARTBEAT_S`): a
    /// client that goes quiet is dropped. hostd pushes `crew_presence {crewmate_id, people}` to every connection when the
    /// people of a chat change, and replies `{people, heartbeat_s}` for the chat just opened. Any role (`see`): it changes nothing but
    /// who sees whom. Nothing is kept or pushed on a server with no member.
    CrewPresenceSet {
        crewmate_id: Option<String>,
        #[serde(default)]
        typing: bool,
    },
    /// Every chat somebody has open and who is in it (cap `crew_presence`): `{rooms: [{crewmate_id, people}]}`.
    CrewPresence {},
    /// What the caller hears and follows (cap `crew_channels`, #1315): `{member, owner, name, notify, follows, channels}`.
    /// `notify` is the member's own `channels` and `quiet_hours` laid over the server's (absent: the server's), `follows` the
    /// `crewmate:<id>` and `task:<id>` whose end they are told of, `channels` how many chats and phones reach them. The owner's
    /// settings are the server's (`crew_policy_set {notify}`). Any role (`see`): it is the caller's own.
    MemberPrefs {},
    /// Change the caller's own notification settings: `notify` (`null` goes back to the server's) and `follows`. What is absent
    /// stays. Replies like `member_prefs`. A member only: the owner's are the server's.
    MemberPrefsSet {
        #[serde(default, deserialize_with = "present")]
        notify: Option<Option<Value>>,
        #[serde(default)]
        follows: Option<Vec<String>>,
    },
    /// Invite a person (cap `crew_invites`, #1313): `role` (`operator` or `viewer`), `name?` (what the join sheet prefills as
    /// their display name), `note?` (up to 280 characters, shown when they join) and `expires_in_s?` (60 to 604800; 24 h
    /// by default). Single use. Replies `{invite: {id, role, name?, note?, created_at, expires_at, created_by, state},
    /// token, code, link, app_link, can, cannot}`: `can` and `cannot` are the ability ids of the role (`member_list.roles`), `owner` is `{name, named}`, `node` the server's id (what a typed `code` needs beside it);
    /// `token` is shown here and never again (hostd keeps a salted hash), `code` is it grouped
    /// for reading aloud, `link` the join page with the invite in its `#` fragment, `app_link` the `atlas://crew/join` one.
    /// Owner only.
    InviteCreate {
        role: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        note: Option<String>,
        #[serde(default)]
        expires_in_s: Option<u64>,
    },
    /// The invites that can still be redeemed: `{invites: [{id, role, name?, note?, created_at, expires_at, created_by,
    /// state: pending|locked}]}`, newest first. No token, no link. Owner only.
    InviteList {},
    /// A new token for the pending invite `id`, with the same role and expiry: the link that was shown stops working.
    /// Replies like `invite_create`. Owner only.
    InviteRenew {
        id: String,
    },
    /// Take an invite back (pending or locked). Replies `{revoked}`. Owner only.
    InviteRevoke {
        id: String,
    },
    /// The crew servers this Mac's desktop knows (`~/.atlas/desktop/crew-servers.json`), which
    /// Atlas Mobile reaches through this hostd (`crate::crew`).
    CrewServers {},
    /// Run `cmd` on crew server `server` through this hostd. A phone may only send what it
    /// could send this hostd directly, with the same scope (`mobile::required_scope`).
    CrewCall {
        server: String,
        cmd: String,
        #[serde(default)]
        args: Value,
    },
    /// The live agent sessions of this computer and their names (cap `agent_mail`, `crate::mail`).
    Agents {},
    /// Send a message to an agent, or answer one (`reply_to`).
    MailPut {
        message: crate::mail::Put,
    },
    /// One message and its answer. `take`: the asker has the answer, no hook hands it over again.
    MailState {
        id: String,
        #[serde(default)]
        take: Option<bool>,
    },
    /// The messages this caller may see, newest last, 100 at most. `take`: an inbox, marked as handed over.
    MailList {
        #[serde(default)]
        who: Option<String>,
        #[serde(default)]
        take: Option<bool>,
        #[serde(default)]
        before: Option<u64>,
    },
    /// What the agent `who` said last.
    MailRead {
        who: String,
    },
    /// The switch that stops all talk between agents; without `on`, how it stands.
    MailQuiet {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Whether the crewmates of the project at `cwd` see the person's agents; without `on`, how it stands.
    MailCrewSees {
        cwd: String,
        #[serde(default)]
        on: Option<bool>,
    },
    /// The `chat_*` commands (cap `chat_run`), declared in [`crate::chat`] and read by [`Request::from_line`]. Not an
    /// untagged variant of this enum: serde would then answer every wrong command with "did not match any variant".
    #[serde(skip_deserializing)]
    Chat(crate::chat::Cmd),
    /// The `computer_*` commands and `folder_list` (cap `computers`), declared in [`crate::computers`] and read like
    /// the chat's.
    #[serde(skip_deserializing)]
    Computer(crate::computers::Cmd),
}

impl HostCmd {
    /// The command a `crew_call` carries, parsed like any request.
    pub fn crew_inner(cmd: &str, args: &Value) -> Result<HostCmd, String> {
        serde_json::from_value(serde_json::json!({"cmd": cmd, "args": args}))
            .map_err(|e| format!("bad crew request: {e}"))
    }
}

/// Build a response line.
pub fn reply(id: u64, res: Result<Value, String>) -> String {
    reply_failure(id, res.map_err(Failure::Text))
}

/// [`reply`] for a request whose failure may carry a code.
pub fn reply_failure(id: u64, res: Result<Value, Failure>) -> String {
    let v = match res {
        Ok(data) => serde_json::json!({"id": id, "ok": true, "data": data}),
        Err(Failure::Text(e)) => serde_json::json!({"id": id, "ok": false, "error": e}),
        Err(Failure::Coded(c)) => {
            serde_json::json!({"id": id, "ok": false, "error": c.message, "code": c.code, "args": c.args})
        }
    };
    v.to_string()
}

/// A request line over [`MAX_LINE_BYTES`]: it was not read.
/// `pty_create` while a live upgrade replaces this daemon.
pub const UPDATING: &str = "hostd.updating";
pub const REQUEST_TOO_LARGE: &str = "hostd.request_too_large";

/// A file hostd reads whole is over its limit (`crate::care::limits`): `{file, max}`.
pub const FILE_TOO_LARGE: &str = "hostd.file_too_large";
/// A command of a part of hostd that is off (`crate::care`): `{part}`.
pub const PART_OFF: &str = "hostd.part_off";
/// The codes a request's failure can carry, with their `args` and `error` (English, as always):
///
/// | code | args | `error` |
/// |---|---|---|
/// | `fs.not_found` | `path` | `not_found` |
/// | `fs.io` | `kind` (`permission_denied` \| `not_a_directory` \| `is_a_directory` \| `already_exists` \| `other`), `path`, `detail` (the OS's own text, `other` only) | the OS's text, e.g. `Permission denied (os error 13)` |
/// | `exec.spawn_failed` | `program`, `reason` (`not_found` \| `permission_denied` \| `other`), `detail` (the OS's own text, `other` only) | `<program>: <the OS's text>` |
/// | `hostd.invalid_argument` | `field`, `reason` (`bad_base64` \| `empty` \| `no_parent` \| `invalid`) | what it always said |
/// | `crew.approval.bypass_disabled` | none | `bypass is not allowed on this crew` |
/// | `crew.approval.unsupported_engine` | `engine`, `mode` | `<engine> has no approval channel: it always runs unattended` |
/// | `crew.approval.forbidden` | none | `only the owner can <what>`: a crewmate's own connection used a command that changes what a crewmate may do (a permission mode, create, update's mode, agent, engine or project, triggers, secrets, limits, settings) |
/// | `crew.crewmate.archived` | `id` | `crewmate <id> is archived` |
/// | `crew.first_mate.ask` | `choices` (`[{id, name}]`), `group`, `archived?` (the name of a first mate archived since the owner was told) | `crew_send` with no first mate set and more than one crewmate to choose from: name one, or make one the first mate; nothing was queued |
/// | `crew.first_mate.nobody` | `group` | `crew_send` found no crewmate to take it |
/// | `crew.memory.busy` | `id` | a task of the crewmate is running, so its memory is not moved now (`crewmate_memory_archive`) |
/// | `crew.memory.small` | `id`, `target` (bytes) | the memory is within the target already: nothing to move |
/// | `crew.github_app.exists` | none | an app is already set up |
/// | `crew.github_app.code_expired` | none | the manifest code is used or past its hour |
/// | `crew.github_app.conversion_failed` | `status` (GitHub's HTTP status, 0 when it was not reached) | GitHub refused the conversion |
/// | `crew.github_app.none` | none | no app is set up |
/// | `crew.github_app.forbidden` | none | the caller is not the owner |
/// | `crew.voice.off` | none | voice is turned off on this crew |
/// | `crew.voice.not_installed` | none | no voice engine is configured or installed |
/// | `crew.voice.engine_failed` | `engine` (its label), `detail` | `<engine> failed: <detail>` (never retried on another engine) |
/// | `crew.voice.too_long` | `max_seconds` | the dictation is over the cap |
/// | `crew.voice.bad_audio` | none | the audio is not 16 kHz mono 16-bit PCM WAV |
/// | `crew.voice.forbidden` | none | a non-owner changed the voice settings |
/// | `crew.group.not_found` | `id` | no group with this id on this server |
/// | `crew.group.name_taken` | `name` | another group has this name (compared without case) |
/// | `crew.group.not_empty` | `id`, `members` (how many) | a group with members is not deleted: move them out first |
/// | `crew.group.slots_over_server` | `sum` (the groups' `max_agents` added up), `server` (the server's `max_agents`) | the groups' limits add up to more than the server has |
/// | `crew.group.forbidden` | none | a crewmate's own connection used a group command (to read or to change) |
/// | `crew.capability.forbidden` | none | a phone asked for a server definition or a grant wider than one crewmate's (a crewmate's own connection gets `crew.approval.forbidden`) |
/// | `crew.capability.not_found` | `id` | a crewmate or a server the command names does not exist |
/// | `crew.capability.invalid` | `field` | a definition or a grants entry that does not check (the text says why) |
/// | `crew.capability.core` | none | a grant names a core tool (`approve`, `ask_user`, `my_capabilities`), which cannot be granted or revoked |
/// | `crew.capability.limit` | `max` | more grants in a file, or more servers, than hostd keeps |
/// | `crew.capability.secret` | `server`, `name` | a server that needs a secret was granted to a crewmate that cannot lease it (none of that name, or revoked) |
/// | `crew.secret.unknown` | `name` | `crew_secret_revoke`, `crew_secret_restore` or `crew_secret_mode_set` named a secret the owner does not hold |
/// | `crew.dry_run.invalid` | `field` (`replay`, `crewmate`, `policy`, `triggers`, `events`, `origin`, `scratch`), `reason` | the dry run cannot be rehearsed: the text says what is wrong with that field |
/// | `crew.replay.newer` | `version`, `max` | the replay is a format this atlas does not read: update atlas |
/// | `crew.knowledge.not_found` | `id` | no knowledge record with this id |
/// | `crew.knowledge.full` | `scope` | the scope holds 200 live records: retract or delete some first |
/// | `crew.knowledge.forbidden` | none | a crewmate's own connection used a knowledge command |
/// | `crew.team.not_found` | `id` | no team with this id on this server |
/// | `crew.team.name_taken` | `name` | another team of the group has this name (compared without case) |
/// | `crew.team.not_empty` | `id`, `members` (how many) | a team with members is not deleted: move them out first |
/// | `crew.org.forbidden` | none | a crewmate's own connection used a team or organization command |
/// | `crew.org.no_group` | `id` | the crewmate is in no group, so it has no team to join: create a group, move it in |
/// | `crew.org.cross_group` | `field` (`reports_to`), `id` | the crewmate named is not in this crewmate's group |
/// | `crew.org.self` | none | a crewmate cannot report to itself |
/// | `crew.org.cycle` | `chain` (crewmate ids) | the manager chosen reports, through others, to this crewmate |
/// | `crew.org.too_deep` | `max` | the change would make a chain of managers longer than `max` (8) |
/// | `crew.org.policy_bound` | `team` | a phone asked to take a crewmate out of a team, or to delete a team, that has policy rules or a budget: the owner does that from the desktop |
/// | `crew.project.folder_outside` | `path` | `crewmate_create` or `crewmate_update` gave a crewmate that runs as its own Linux user a folder project (`{kind: "path"}`) outside its own directory, the only place the spawn helper starts it: use a git project, or a folder inside the crewmate's directory |
/// | `crew.engine_account.key_refused` | `engine`, `reason` (`rejected` \| `unreachable` \| `empty` \| `long`), `status` (the provider's HTTP status, `rejected` only) | `crew_engine_account_add` did not add an API key account: the provider refused the key, could not be asked, or the text is not a key |
/// | `crew.engine_account.unsupported` | `engine`, `reason` (`engine` \| `isolated_codex`) | `crew_engine_account_add` named an engine that takes one sign-in only, or a Codex subscription account where crewmates run as their own Linux user: add an API key account |
/// | `crew.group.project_outside` | `group` (id), `project` (a normalized repository URL) | a member's Git project or GitHub automation is outside the group's `projects`, in `crewmate_update`, `crewmate_triggers_set` or a `crewmate_set_group` into that group |
/// | `crew.audit.forbidden` | none | a crewmate's own connection used `crew_audit_verify`, `crew_audit_head` or `crew_audit_key` |
/// | `crew.audit.key_unavailable` | none | the server's audit key could not be read or written, so a head or an export cannot be signed |
/// | `crew.trigger.not_found` | `id`, `trigger` | `crewmate_trigger_run` named an automation the crewmate does not have |
/// | `crew.trigger.disabled` | `id`, `trigger` | the automation is off: turn it on first |
/// | `crew.trigger.held` | none | the server, the crewmate's group or the crewmate is paused or archived |
/// | `crew.trigger.skipped` | `reason` (`duplicate`, `cooldown`, `rate`, `budget`, `cap`, `already_queued`, ... as `trigger_skipped` audits it) | the start gate refused this start |
/// | `device.forbidden` | `scope` (`read`, `act`, `approve`, `term_read`, `term_write`) | `forbidden: <scope>`: a paired device (a phone, or an Atlas Desktop paired over iroh) asked for something its scopes do not include |
/// | `crew.recruit.engine_failed` | `engine`, `why` | `<engine> could not answer: <why>` (`crew_recruit_turn`: it did not start, took over 45 s, exited with an error, or printed no usable reply) |
/// | `crew.recruit.unsupported_engine` | `engine` | `<engine> cannot speak for a crewmate being recruited` (`crew_recruit_turn` drives `claude` and `omp` only) |
/// | `crew.member.forbidden` | `role` (the caller's), `ability` (`see`, `task`, `answer`, `mode`, `rails`, `policy`, `budgets`, `secrets`, `bypass`, `settings`, `crew`, `members`, `computer`), `needs` (the least role that may) | `only the owner can <what>: your role on this crew is <role>` (or `to <what> you need the <needs> role: ...`): a member's device used a command above its role (`member_list.roles` is the table); on a paired phone this is checked before the phone's own allow-list, so a member's phone is told its role even for a call no phone may make |
/// | `crew.member.unknown` | `member` | the device belongs to a member this crew no longer has: assign it again |
/// | `crew.member.not_found` | `id` | no member with this id |
/// | `crew.member.owner_fixed` | `what` (`role`, `membership`) | a crew has one owner: their role cannot change and they cannot be removed |
/// | `crew.card.answered` | `member` (id), `name`, `at` (unix seconds) | another person answered this approval or card first (a crew with members): `already answered by <name>` |
/// | `crew.invite.invalid` | none | `invite_preview` or `invite_redeem`: the token names no invite, or its secret is wrong (five wrong ones lock the invite it names) |
/// | `crew.invite.expired` | `server`, `owner?` | the invite is past its expiry: ask the owner for a new one |
/// | `crew.invite.used` | `server`, `owner?` | the invite was already redeemed |
/// | `crew.invite.revoked` | `server`, `owner?` | the owner took the invite back |
/// | `crew.invite.locked` | `server`, `owner?` | five wrong tokens locked it |
/// | `crew.invite.not_found` | `id` | `invite_revoke` or `invite_renew` named no invite |
/// | `crew.invite.not_pending` | `id`, `state` (`expired`, `redeemed`, `revoked`) | the invite is over: make a new one |
/// | `crew.invite.github` | `login`, `why` (`unknown`, `unreachable`) | the GitHub login given to `invite_redeem` could not be resolved: nothing was spent, correct it or leave it empty |
/// | `computer.unknown` | `computer` | no computer here has that name or id: nothing ran, here or elsewhere |
/// | `computer.ambiguous` | `computer` | more than one computer has that name: name it by id |
/// | `computer.unreachable` | `name`, `why` | no route answered |
/// | `computer.removed` | `name` | that computer no longer lets this one in: add it again |
/// | `computer.needs_person` | | a `computer_*` change asked by an agent, a phone or another computer |
/// | `computer.bad_link` | `why` | not a computer's code, or this computer itself |
/// | `computer.bad_code` | `why` | the code was used, is past its time or is not the one shown |
/// | `computer.code_unknown` | | the short code found nothing: wrong, used, past its time, or an Atlas there without one |
/// | `computer.offline` | | the short code could not be looked up: no internet on this computer |
/// | `computer.not_confirmed` | | nobody on the other computer said yes |
/// | `computer.outdated` | `name` | the other computer's Atlas knows no computers: update it |
/// | `computer.ssh` | `why` | SSH did not get there |
/// | `mail.refused` | `reason` (`unknown_sender`, `unknown_name`, `unknown_computer`, `ended`, `own`, `empty`, `too_long`, `quiet`, `more_power`, `repeated`, `rate`, `loop`, `no_message`, `person_only`, `members`, `renamed`), `next`, `agent?`, `computer?`, `id?` | a `mail_*` command, or an agent's `agent_send`, was refused: nothing was sent |
/// | `term.agent_refused` | `pty`, `reason` (`own`, `no_agent`, `needs_person`, `unknown`, `control_keys`, `quiet`, `more_power`) | `pty_write` with `from_agent` into the writer's own terminal, one with no agent in front, one whose agent waits for a person, or one whose state cannot be told, or of bytes that are not text: nothing was typed |
/// | `hostd.updating` | | `pty_create` reached a hostd that a newer one is replacing: nothing was started, ask again |
/// | `worktree.locked` | `path`, `reason` (the lock's own text, empty when it has none), `owner?` (`session:<id>`, from the `owner=` grammar of `atlas_core::worktree_lock`) | `worktree_remove` named a worktree locked by anybody but Atlas (an agent session, a person): nothing was removed; its holder unlocks it (`git worktree unlock`). Atlas's own `owner=app:atlas` locks are released by the removal itself |
///
/// A client reads the code only when it knows it (`client::reply_error`), else it has the text. A new code is added
/// here, to the desktop's catalog (`apps/desktop/src/lib/hostMessages.ts`) and to its fixture test in one change.
pub const REPLY_CODES: &[&str] = &[
    crate::computers::UNKNOWN,
    crate::computers::AMBIGUOUS,
    crate::computers::UNREACHABLE,
    crate::computers::REMOVED,
    crate::computers::NEEDS_PERSON,
    crate::computers::BAD_LINK,
    crate::computers::BAD_CODE,
    crate::computers::NOT_CONFIRMED,
    crate::computers::CODE_UNKNOWN,
    crate::computers::OFFLINE,
    crate::computers::OUTDATED,
    crate::computers::SSH,
    FILE_TOO_LARGE,
    PART_OFF,
    UPDATING,
    crate::agent_input::REFUSED,
    crate::mail::REFUSED,
    FS_NOT_FOUND,
    FS_IO,
    EXEC_SPAWN_FAILED,
    INVALID_ARGUMENT,
    APPROVAL_BYPASS_DISABLED,
    APPROVAL_UNSUPPORTED_ENGINE,
    APPROVAL_FORBIDDEN,
    APPROVAL_STALE,
    APPROVAL_INPUT_UNSEEN,
    crate::chat::error::UNKNOWN_ENGINE,
    crate::chat::error::ENGINE_MISSING,
    crate::chat::error::UNKNOWN,
    crate::chat::error::BAD_FOLDER,
    crate::chat::error::BAD_SESSION,
    crate::chat::error::IN_TERMINAL,
    crate::chat::error::RELEASED,
    crate::chat::error::BUSY,
    crate::chat::error::RELEASE_CANCELLED,
    crate::chat::error::UNSUPPORTED,
    crate::chat::error::ASK_GONE,
    crate::chat::error::NOT_QUEUED,
    crate::chat::error::EMPTY,
    crate::chat::error::STORE,
    crate::chat::error::FORBIDDEN,
    crate::chat::error::NOT_TRUSTED,
    crate::chat::error::RECORD_NEWER,
    crate::chat::error::RECORD_UNREADABLE,
    crate::chat::error::TOO_MANY,
    crate::chat::error::PICTURE_GONE,
    crate::chat::error::UPGRADING,
    REQUEST_TOO_LARGE,
    crate::chat::error::BAD_ANSWER,
    crate::chat::error::BAD_UPLOAD,
    crate::crew::CREWMATE_ARCHIVED,
    crate::crew::github::app::EXISTS,
    crate::crew::github::app::CODE_EXPIRED,
    crate::crew::github::app::CONVERSION_FAILED,
    crate::crew::github::app::NONE,
    crate::crew::github::app::FORBIDDEN,
    crate::crew::voice::OFF,
    crate::crew::voice::NOT_INSTALLED,
    crate::crew::voice::ENGINE_FAILED,
    crate::crew::voice::TOO_LONG,
    crate::crew::voice::BAD_AUDIO,
    crate::crew::voice::FORBIDDEN,
    crate::crew::groups::NOT_FOUND,
    crate::crew::groups::NAME_TAKEN,
    crate::crew::groups::NOT_EMPTY,
    crate::crew::groups::FORBIDDEN,
    crate::crew::groups::SLOTS_OVER_SERVER,
    crate::crew::groups::PROJECT_OUTSIDE,
    crate::crew::handlers::crewmates::FOLDER_OUTSIDE,
    crate::crew::handlers::capability::FORBIDDEN,
    crate::crew::handlers::capability::NOT_FOUND,
    crate::crew::handlers::capability::INVALID,
    crate::crew::handlers::capability::CORE_TOOL,
    crate::crew::handlers::capability::LIMIT,
    crate::crew::handlers::capability::SECRET,
    crate::crew::secrets::UNKNOWN,
    crate::crew::dry_run::INVALID,
    crate::crew::dry_run::script::NEWER,
    crate::crew::knowledge::NOT_FOUND,
    crate::crew::knowledge::FULL,
    crate::crew::knowledge::FORBIDDEN,
    crate::crew::org::TEAM_NOT_FOUND,
    crate::crew::org::TEAM_NAME_TAKEN,
    crate::crew::org::TEAM_NOT_EMPTY,
    crate::crew::org::FORBIDDEN,
    crate::crew::org::NO_GROUP,
    crate::crew::org::CROSS_GROUP,
    crate::crew::org::SELF_REPORT,
    crate::crew::org::CYCLE,
    crate::crew::org::TOO_DEEP,
    crate::crew::org::POLICY_BOUND,
    crate::crew::audit_chain::FORBIDDEN,
    crate::crew::audit_chain::KEY_UNAVAILABLE,
    crate::crew::recruit::ENGINE_FAILED,
    crate::crew::recruit::UNSUPPORTED_ENGINE,
    crate::crew::engine_accounts::KEY_REFUSED,
    crate::crew::engine_accounts::UNSUPPORTED,
    crate::crew::triggers::manual::NOT_FOUND,
    crate::crew::triggers::manual::DISABLED,
    crate::crew::triggers::manual::HELD,
    crate::crew::triggers::manual::SKIPPED,
    crate::crew::members::FORBIDDEN,
    crate::crew::members::UNKNOWN,
    crate::crew::members::NOT_FOUND,
    crate::crew::members::OWNER_FIXED,
    crate::crew::routing::ANSWERED,
    crate::crew::routing::END_USER_ONLY,
    crate::crew::members::invites::INVALID,
    crate::crew::members::invites::EXPIRED,
    crate::crew::members::invites::USED,
    crate::crew::members::invites::REVOKED,
    crate::crew::members::invites::LOCKED,
    crate::crew::members::invites::NOT_FOUND,
    crate::crew::members::invites::NOT_PENDING,
    crate::crew::members::invites::GITHUB,
    crate::mobile::FORBIDDEN,
    atlas_core::worktree_lock::LOCKED,
    crate::agents::serve::SESSION_MISSING,
    crate::agents::serve::SESSION_UNREADABLE,
    crate::agents::serve::BUSY,
    crate::pty::input::INPUT_FULL,
];
pub const FS_IO: &str = "fs.io";
pub const APPROVAL_BYPASS_DISABLED: &str = "crew.approval.bypass_disabled";
pub const APPROVAL_UNSUPPORTED_ENGINE: &str = "crew.approval.unsupported_engine";
/// `crew.approval.stale` (`args: {}`): `agent_approve` carried the `action_hash` of a call that is not the one waiting.
pub const APPROVAL_STALE: &str = "crew.approval.stale";
/// `crew.approval.input_unseen` (`args: {}`): `agent_approve {allow: true}` of a call whose event left its input out
/// (`tool_input_omitted`) did not carry the `input_sha256` of that input: the client did not show it.
pub const APPROVAL_INPUT_UNSEEN: &str = "crew.approval.input_unseen";
pub const APPROVAL_FORBIDDEN: &str = "crew.approval.forbidden";

/// The `pty_title` push for the title a `pty_attach` answer carries, or `None` when it has none. A
/// program that titles its terminal once, before a client attached (PowerShell does at start), would
/// otherwise never reach that client: the push went out while nobody listened.
pub fn title_event(pty: &str, attach: &Value) -> Option<Value> {
    let title = attach["title"].as_str().filter(|t| !t.is_empty())?;
    Some(serde_json::json!({"ev": "pty_title", "pty": pty, "title": title}))
}

/// The first client line: `{"hello":{token,client,proto}}`.
pub fn hello_line(token: &str, client: &str) -> String {
    serde_json::json!({"hello": {"token": token, "client": client, "proto": PROTO}}).to_string()
}

/// Write each queued line (plus `\n`) to `w` until the queue closes or the peer is gone;
/// returns the writer so a connection can be taken over afterwards.
pub(crate) async fn write_lines<W: tokio::io::AsyncWrite + Unpin>(
    mut rx: crate::pty::OutRx,
    mut w: W,
) -> W {
    use tokio::io::AsyncWriteExt;
    while let Some(mut l) = rx.recv().await {
        l.push('\n');
        if w.write_all(l.as_bytes()).await.is_err() {
            break;
        }
    }
    w
}

#[cfg(test)]
mod parse_tests;
#[cfg(test)]
mod tests {
    use atlas_core::progress::Coded;
    // A code listed twice shows twice in the catalog test and the fixture: each is listed once.
    #[test]
    fn every_reply_code_is_listed_once() {
        let mut seen = std::collections::HashSet::new();
        for code in REPLY_CODES {
            assert!(seen.insert(*code), "{code} is in REPLY_CODES twice");
        }
    }

    // The approval records (#688) are reported so a client sends `action_hash` and `grant_ttl_minutes` only to a
    // hostd that knows them (an older one would drop them without a word).
    #[test]
    fn a_crew_server_reports_the_approval_records_cap_and_no_other_hostd_does() {
        assert!(caps(true).contains(&"approval_records"));
        assert!(!caps(false).contains(&"approval_records"));
    }

    use super::*;

    #[test]
    fn crewmate_action_answer_and_resume_parse_under_wire_names() {
        let answer: Request = serde_json::from_str(
            r#"{"id":10,"cmd":"crewmate_action_answer","args":{"id":"bot1","task":"t1","value":"secret"}}"#,
        ).unwrap();
        assert!(matches!(answer.cmd, HostCmd::CrewmateActionAnswer { .. }));
        if let HostCmd::CrewmateActionAnswer {
            id,
            task,
            value,
            attachments,
            ..
        } = answer.cmd
        {
            assert_eq!(id, "bot1");
            assert_eq!(task, "t1");
            assert_eq!(value, "secret");
            assert!(attachments.is_empty(), "optional: older clients send none");
        }
        let resume: Request =
            serde_json::from_str(r#"{"id":11,"cmd":"crew_github_connect_resume","args":{}}"#)
                .unwrap();
        assert!(matches!(resume.cmd, HostCmd::CrewGithubConnectResume {}));
    }

    #[test]
    fn parses_tagged_requests_with_defaults() {
        let r: Request = serde_json::from_str(
            r#"{"id":7,"cmd":"pty_create","args":{"cwd":"/tmp","argv":["sh"]}}"#,
        )
        .unwrap();
        assert_eq!(r.id, 7);
        match r.cmd {
            HostCmd::PtyCreate(c) => assert_eq!((c.cols, c.rows), (80, 24)),
            other => panic!("{other:?}"),
        }
        let r: Request = serde_json::from_str(r#"{"id":1,"cmd":"pty_list","args":{}}"#).unwrap();
        assert!(matches!(r.cmd, HostCmd::PtyList {}));
        assert!(serde_json::from_str::<Request>(r#"{"id":1,"cmd":"nope","args":{}}"#).is_err());
    }

    /// `root` is the worktree that opened the document (dependency files are served from it). It is
    /// optional on the wire: a desktop that predates it must keep working.
    #[test]
    fn lsp_open_carries_the_worktree_root_and_stays_optional() {
        let with: Request = serde_json::from_str(
            r#"{"id":1,"cmd":"lsp_open","args":{"path":"/p/a.rs","language_id":"rust","text":"","root":"/p"}}"#,
        )
        .unwrap();
        match with.cmd {
            HostCmd::LspOpen { root, .. } => assert_eq!(root.as_deref(), Some("/p")),
            other => panic!("{other:?}"),
        }
        let without: Request = serde_json::from_str(
            r#"{"id":2,"cmd":"lsp_open","args":{"path":"/p/a.rs","language_id":"rust","text":""}}"#,
        )
        .unwrap();
        match without.cmd {
            HostCmd::LspOpen { root, .. } => assert!(root.is_none()),
            other => panic!("{other:?}"),
        }
    }

    /// A failed reply keeps `error`, the English text every client has always read, and adds `code` and `args`;
    /// a reply without them (an older daemon) is a plain text error on the client.
    #[test]
    fn a_coded_failure_keeps_the_error_text_and_adds_code_and_args() {
        let coded = Coded::new(
            "fs.not_found",
            serde_json::json!({"path": "/w/a"}),
            "not_found",
        );
        let v: Value = serde_json::from_str(&reply_failure(4, Err(coded.into()))).unwrap();
        assert_eq!(v["id"], 4);
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"], "not_found");
        assert_eq!(v["code"], "fs.not_found");
        assert_eq!(v["args"], serde_json::json!({"path": "/w/a"}));

        let v: Value = serde_json::from_str(&reply(4, Err("boom".into()))).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"id": 4, "ok": false, "error": "boom"})
        );
        let e = crate::client::reply_error(&v);
        assert!(e.downcast_ref::<Coded>().is_none());
        assert_eq!(e.to_string(), "boom");

        // A code this build has never heard of is the text alone, never a half-known failure.
        let future = serde_json::json!({"ok": false, "error": "no way", "code": "fs.from_the_future", "args": {}});
        let e = crate::client::reply_error(&future);
        assert!(e.downcast_ref::<Coded>().is_none());
        assert_eq!(e.to_string(), "no way");
    }

    /// Contract with the desktop: `testdata/hostd/hostd-reply-errors.json` is the REAL wire shape
    /// of every coded failure of a request: each sample is built by the function hostd uses, written as the reply
    /// line, read back by the client, and the `{code, args, message}` the desktop receives is what is stored, next to
    /// [`REPLY_CODES`], which `apps/desktop/src/lib/hostReplyText.test.ts` renders from the catalog. `UPDATE_FIXTURES=1`
    /// regenerates it.
    #[tokio::test]
    async fn reply_errors_json_contract() {
        use std::io::{Error, ErrorKind as K};
        // The OS's own words, fixed: the fixture is the same on every runner.
        let os = |kind, text: &str| Error::new(kind, text.to_string());
        let cwd = std::env::temp_dir();
        let cwd = cwd.to_str().unwrap();
        let Err(atlas_core::progress::Failure::Coded(empty_argv)) =
            atlas_core::exec::run("/", &[], &BTreeMap::new(), None, 1000).await
        else {
            panic!("an empty argv is a coded failure");
        };
        let samples = [
            crate::fs::coded(
                &os(K::NotFound, "No such file or directory (os error 2)"),
                "/work/old-name.txt",
            ),
            crate::fs::coded(
                &os(K::PermissionDenied, "Permission denied (os error 13)"),
                "/work/locked",
            ),
            crate::fs::coded(
                &os(K::NotADirectory, "Not a directory (os error 20)"),
                "/work/README.md",
            ),
            crate::fs::coded(
                &os(K::IsADirectory, "Is a directory (os error 21)"),
                "/work/src",
            ),
            crate::fs::coded(
                &os(K::AlreadyExists, "File exists (os error 17)"),
                "/work/src",
            ),
            crate::fs::coded(
                &os(K::Other, "Read-only file system (os error 30)"),
                "/work/readonly",
            ),
            atlas_core::exec::spawn_failed(
                "git",
                cwd,
                &os(K::NotFound, "No such file or directory (os error 2)"),
            ),
            atlas_core::exec::spawn_failed(
                "/opt/tools/lint",
                cwd,
                &os(K::PermissionDenied, "Permission denied (os error 13)"),
            ),
            atlas_core::exec::spawn_failed(
                "sh",
                cwd,
                &os(K::Other, "Exec format error (os error 8)"),
            ),
            // The same OS error when the working folder is the missing one.
            atlas_core::exec::spawn_failed(
                "git",
                "/work/gone",
                &os(K::NotFound, "No such file or directory (os error 2)"),
            ),
            crate::fs::write("/work/a.txt", "***", None).unwrap_err(),
            crate::fs::write("/", "", None).unwrap_err(),
            empty_argv,
            invalid_argument("org", "invalid", "org: not a GitHub login"),
            crate::crew::approval::bypass_disabled(),
            crate::crew::approval::unsupported_engine("codex", crate::crew::store::Mode::Ask),
            crate::crew::approval::refusal("change a permission mode"),
            crate::crew::approval::stale(),
            crate::crew::approval::input_unseen(),
            crate::crew::handlers::status::archived("crewmate-1"),
            crate::crew::github::app::exists(),
            crate::crew::github::app::code_expired(),
            crate::crew::github::app::conversion_failed(503, "GitHub refused the conversion: down"),
            crate::crew::github::app::none(),
            crate::crew::github::app::forbidden(),
            crate::crew::voice::off(),
            crate::crew::voice::not_installed(),
            crate::crew::voice::engine_failed(
                "whisper.cpp (small)",
                "whisper-cli exited with status 1",
            ),
            crate::crew::voice::too_long(),
            crate::crew::voice::bad_audio(),
            crate::crew::voice::forbidden(),
            crate::crew::groups::not_found("g-1a2b"),
            crate::crew::groups::name_taken("Alpha"),
            crate::crew::groups::not_empty("g-1a2b", "Alpha", 2),
            crate::crew::groups::forbidden(),
            crate::crew::groups::slots_over_server(5, 4),
            crate::crew::groups::outside("g-1a2b", "Alpha", "https://github.com/acme/beta"),
            crate::crew::handlers::crewmates::folder_outside("/srv/demo-app"),
            crate::crew::engine_accounts::key_refused(
                "claude",
                "rejected",
                Some(401),
                "the provider refused the key (HTTP 401): check it and add it again",
            ),
            crate::crew::engine_accounts::unsupported(
                "omp",
                "engine",
                "omp takes one sign-in only: it has no accounts to add",
            ),
            crate::crew::engine_accounts::unsupported(
                "codex",
                "isolated_codex",
                "codex subscription accounts cannot be kept where crewmates run as their own Linux user: add an API key account",
            ),
            crate::crew::handlers::capability::forbidden_coded(),
            crate::crew::handlers::capability::not_found_coded("linear"),
            crate::crew::handlers::capability::invalid_coded(
                "definition",
                "name is not a server name",
            ),
            crate::crew::handlers::capability::core_coded("grant \"x\": ask_user is a core tool"),
            crate::crew::handlers::capability::limit_coded(64),
            crate::crew::handlers::capability::secret_coded("linear", "LINEAR_API_KEY"),
            crate::crew::secrets::unknown("NPM_TOKEN"),
            crate::crew::dry_run::invalid(
                "events",
                "event 2: the crewmate has no enabled trigger of kind webhook to give it to",
            ),
            crate::crew::dry_run::script::newer(2),
            crate::crew::knowledge::not_found("k-1a2b"),
            crate::crew::knowledge::full("team:g-1a2b"),
            crate::crew::knowledge::forbidden(),
            crate::crew::org::team_not_found("t-9f"),
            crate::crew::org::team_name_taken("Builders"),
            crate::crew::org::team_not_empty("t-9f", 2),
            crate::crew::org::forbidden(),
            crate::crew::org::no_group("crewmate-1"),
            crate::crew::org::cross_group("reports_to", "crewmate-2"),
            crate::crew::org::self_report(),
            crate::crew::org::cycle(&["b".to_string(), "a".to_string(), "boss".to_string()]),
            crate::crew::org::too_deep(),
            crate::crew::org::policy_bound("t-9f"),
            crate::crew::audit_chain::forbidden(),
            crate::crew::audit_chain::key_unavailable(&os(
                K::PermissionDenied,
                "Permission denied (os error 13)",
            )),
            crate::crew::recruit::engine_failed("claude", "claude took over 45s"),
            crate::crew::recruit::unsupported_engine("codex"),
            crate::crew::triggers::manual::not_found("crew-1", "nightly"),
            crate::crew::triggers::manual::disabled("crew-1", "nightly"),
            crate::crew::triggers::manual::held(),
            crate::crew::triggers::manual::skipped(crate::crew::triggers::gate::Reason::Cooldown),
            crate::crew::members::forbidden(
                crate::crew::members::Role::Viewer,
                crate::crew::members::Ability::Secrets,
            ),
            crate::crew::members::forbidden(
                crate::crew::members::Role::Viewer,
                crate::crew::members::Ability::Task,
            ),
            // What a member's phone hears for a policy, a secret or a member call (it used to be "not available on mobile").
            crate::crew::members::forbidden(
                crate::crew::members::Role::Operator,
                crate::crew::members::Ability::Secrets,
            ),
            crate::crew::members::forbidden(
                crate::crew::members::Role::Operator,
                crate::crew::members::Ability::Policy,
            ),
            crate::crew::members::forbidden(
                crate::crew::members::Role::Operator,
                crate::crew::members::Ability::Members,
            ),
            crate::crew::members::unknown("m-1a2b3c4d"),
            crate::crew::members::not_found("m-1a2b3c4d"),
            crate::crew::members::owner_fixed("role"),
            crate::crew::routing::Answered {
                member: "m-1a2b3c4d".into(),
                name: "Ana".into(),
                at: 1_772_452_920,
                device: None,
                kind: Default::default(),
                via: None,
            }
            .coded(),
            crate::crew::routing::end_user_only(&crate::crew::author::Author {
                kind: crate::crew::author::AuthorKind::EndUser,
                id: "koatla:u-42".into(),
                name: "Eduardo".into(),
                via: Some("Koatla".into()),
            }),
            crate::mobile::forbidden(crate::mobile::Scope::TermWrite),
            crate::crew::members::invites::invalid(),
            crate::crew::members::invites::ended_coded(
                crate::crew::members::invites::State::Expired,
                serde_json::json!({"server": "box", "owner": "Ana"}),
            ),
            crate::crew::members::invites::ended_coded(
                crate::crew::members::invites::State::Redeemed,
                serde_json::json!({"server": "box"}),
            ),
            crate::crew::members::invites::ended_coded(
                crate::crew::members::invites::State::Revoked,
                serde_json::json!({"server": "box", "owner": "Ana"}),
            ),
            crate::crew::members::invites::ended_coded(
                crate::crew::members::invites::State::Locked,
                serde_json::json!({"server": "box", "owner": "Ana"}),
            ),
            crate::crew::members::invites::not_found("i-1a2b3c4d"),
            crate::crew::members::invites::not_pending(
                "i-1a2b3c4d",
                crate::crew::members::invites::State::Redeemed,
            ),
            crate::crew::members::invites::github_failure("luan-dev", "unknown"),
            crate::crew::members::invites::github_failure("luan-dev", "unreachable"),
            atlas_core::worktree_lock::locked(
                "/work/shop-wt/fix-login",
                "owner=session:01a2490f guard work",
            ),
            atlas_core::worktree_lock::locked("/work/shop-wt/fix-login", "do not touch"),
            crate::pty::input::full("p1"),
        ];
        let mut chats = crate::chat::error::samples();
        chats.push(Coded::new(
            REQUEST_TOO_LARGE,
            serde_json::json!({ "max": MAX_LINE_BYTES }),
            "too large",
        ));
        chats.extend(crate::agents::serve::samples());
        chats.push(crate::agent_input::refused("p1", "needs_person"));
        chats.push(crate::mail::sample());
        chats.extend(crate::computers::samples());
        chats.extend(crate::care::samples());
        chats.push(Coded::new(
            UPDATING,
            serde_json::json!({}),
            "hostd is updating: ask again",
        ));
        let errors: Vec<Value> = samples
            .iter()
            .chain(&chats)
            .map(|c| {
                let v: Value =
                    serde_json::from_str(&reply_failure(1, Err(c.clone().into()))).unwrap();
                assert_eq!(v["error"], c.message.as_str(), "the text is the old one");
                let e = crate::client::reply_error(&v);
                let got = e
                    .downcast_ref::<Coded>()
                    .expect("the client reads the code")
                    .wire();
                assert_eq!(got, c.wire(), "the reply keeps code, args and text");
                got
            })
            .collect();
        for code in REPLY_CODES {
            assert!(
                errors.iter().any(|e| e["code"] == *code),
                "no sample for {code}"
            );
        }
        for e in &errors {
            assert!(
                REPLY_CODES.contains(&e["code"].as_str().unwrap()),
                "{e} is not in REPLY_CODES"
            );
        }
        let value = serde_json::json!({"codes": REPLY_CODES, "errors": errors});

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/hostd/hostd-reply-errors.json");
        let mut buf = Vec::new();
        let mut ser = serde_json::Serializer::with_formatter(
            &mut buf,
            serde_json::ser::PrettyFormatter::with_indent(b"\t"),
        );
        serde::Serialize::serialize(&value, &mut ser).unwrap();
        let fresh = String::from_utf8(buf).unwrap() + "\n";
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, &fresh).unwrap();
        }
        let committed: Value = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("fixture missing: UPDATE_FIXTURES=1"),
        )
        .unwrap();
        assert_eq!(
            committed, value,
            "stale fixture: re-run with UPDATE_FIXTURES=1"
        );
    }
}
