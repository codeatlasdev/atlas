//! Everything else a crewmate or the crew keeps: memory, routines, triggers, secrets, Telegram, push
//! tokens, the crew-wide reply settings and the engine limits.

use serde_json::{Value, json};

use super::super::actor::Actor;
use super::super::store::limits::{MAX_CONCURRENCY, MAX_QUEUE_CAP};
use super::super::store::{Mode, Routine, Trigger, TriggerKind};
use super::super::{events, memory, now_s, schedule, triggers};
use crate::protocol::{Failure, invalid_argument};
use crate::server::Hub;
use atlas_core::progress::Coded;

/// `CrewmateMemory`: the text (or, with `archive`, what hostd moved out of it) and the sizes (`memory::report`).
pub(crate) fn memory(hub: &Hub, id: String, archive: bool) -> Result<Value, String> {
    let text = if archive {
        hub.crew
            .store
            .read_memory_archive(&id, memory::ARCHIVE_READ_MAX)
    } else {
        hub.crew.store.read_memory(&id)
    };
    Ok(json!({ "text": text, "memory": memory::report(hub, &id) }))
}

/// `crew.memory.busy`: a task of the crewmate is running, so its memory is not moved now.
pub(crate) const MEMORY_BUSY: &str = "crew.memory.busy";
/// `crew.memory.small`: the memory is within 48 KiB already, there is nothing to move.
pub(crate) const MEMORY_SMALL: &str = "crew.memory.small";

/// `CrewmateMemoryArchive`: the owner moves the oldest sections of `memory.md` to `memory.archive.md` (`memory::archive`).
pub(crate) fn archive_memory(hub: &Hub, id: String, origin: &str) -> Result<Value, Failure> {
    use memory::Refused;
    hub.crew
        .store
        .load_crewmate(&id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    match memory::archive(hub, &id, &memory::By::Owner(origin)) {
        Ok(moved) => {
            hub.broadcast(events::crewmate_updated(&id));
            Ok(moved.to_json())
        }
        Err(e @ Refused::Busy) => {
            Err(Coded::new(MEMORY_BUSY, json!({"id": id}), e.to_string()).into())
        }
        Err(e @ Refused::Nothing) => Err(Coded::new(
            MEMORY_SMALL,
            json!({"id": id, "target": memory::TARGET_BYTES}),
            e.to_string(),
        )
        .into()),
        Err(Refused::Io(e)) => Err(format!("memory: {e}").into()),
    }
}

/// `CrewmateMemorySet`: the owner replaces `memory.md`. `origin` is who is asking (`Hub::origin_of`).
pub(crate) fn set_memory(
    hub: &Hub,
    id: String,
    text: String,
    origin: &str,
) -> Result<Value, Failure> {
    hub.crew
        .store
        .write_memory(&id, &text)
        .map_err(|e| format!("write_memory: {e}"))?;
    // What was stored (the file is capped), so the line says what an agent will read.
    hub.crew.audit.memory_changed(
        &id,
        None,
        &hub.crew.store.read_memory(&id),
        &Actor::of(hub, origin),
    );
    Ok(json!({}))
}

/// `CrewmateRoutineSet`: the command of the cron routines, kept for the clients that still send it (#690). Routines
/// are schedule triggers now: each routine of `routines` is added as a schedule trigger with its id, or, when the
/// crewmate has a schedule trigger of that id, updates its cron, prompt and `enabled`. Nothing is removed (an
/// automation is removed with `crewmate_triggers_set`), and `crewmate_list` has no routines left to list.
pub(crate) fn set_routines(hub: &Hub, id: String, routines: Vec<Value>) -> Result<Value, String> {
    // A trigger firing stamps `last_fired` in the same file: not between this load and save.
    let _update = hub.crew.store.lock_crewmate_update();
    let mut crewmate = hub
        .crew
        .store
        .load_crewmate(&id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let parsed: Vec<Routine> =
        serde_json::from_value(json!(routines)).map_err(|e| format!("invalid routines: {e}"))?;
    let old = audit_triggers(&crewmate.triggers);
    for r in parsed {
        // A cron kept as it is stays, even when it no longer parses (one saved under an older cron parser): it must
        // not block editing the others, and `crewmate_list` marks it `invalid` until the user fixes or deletes it.
        // Only what is new or changed is validated.
        match crewmate.triggers.iter_mut().find(|t| t.id == r.id) {
            Some(t) => {
                let TriggerKind::Schedule { cron } = &mut t.kind else {
                    return Err(format!(
                        "the id {} belongs to an automation that is not a schedule",
                        r.id
                    ));
                };
                if *cron != r.cron {
                    schedule::validate_cron(&r.cron)?;
                    *cron = r.cron;
                }
                t.prompt = r.prompt;
                t.enabled = r.enabled;
            }
            None => {
                schedule::validate_cron(&r.cron)?;
                crewmate.triggers.push(Trigger {
                    id: r.id,
                    kind: TriggerKind::Schedule { cron: r.cron },
                    enabled: r.enabled,
                    prompt: r.prompt,
                    last_fired: r.last_run,
                    tz: None,
                    next_fire: None,
                    session: None,
                    gate: Default::default(),
                });
            }
        }
    }
    hub.crew
        .store
        .save_crewmate(&crewmate)
        .map_err(|e| format!("save_crewmate: {e}"))?;
    hub.crew.audit.record(
        Some(&id),
        "config_changed",
        json!({"field": "triggers", "from": old, "to": audit_triggers(&crewmate.triggers)}),
    );
    hub.broadcast(events::crewmate_updated(&id));
    Ok(json!({}))
}

/// `CrewmateTriggerRun`: the owner starts one automation now, through the start gate (`triggers::manual`). `{task_id}`.
pub(crate) fn run_trigger(hub: &Hub, id: String, trigger: String) -> Result<Value, Failure> {
    let task_id = triggers::manual::run_now(hub, &id, &trigger)?;
    Ok(json!({ "task_id": task_id }))
}

/// The fields of a trigger that are its limits (`store::Gate`).
const GATE_KEYS: [&str; 8] = [
    "cooldown_s",
    "max_per_hour",
    "max_queued",
    "missed",
    "quiet_ok",
    "read_only",
    "actions",
    "card_timeout_minutes",
];

/// The limits that came after the editors which send the first five every time (`null` for one that is not set): kept
/// as stored unless the sent automation names them.
const LATER_GATE_KEYS: [&str; 4] = ["max_queued", "read_only", "actions", "card_timeout_minutes"];

/// `CrewmateTriggersSet`
pub(crate) fn set_triggers(hub: &Hub, id: String, triggers: Vec<Value>) -> Result<Value, Failure> {
    // A trigger firing stamps `last_fired` in the same file: not between this load and save.
    let _update = hub.crew.store.lock_crewmate_update();
    let mut crewmate = hub
        .crew
        .store
        .load_crewmate(&id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let old_triggers = crewmate.triggers.clone();
    let baseline_now = now_s();
    // The authors a group gave this crewmate (#805): for a GitHub automation that does not name its own.
    let group_authors = hub.crew.store.crewmate_authors(&id);
    let group = hub.crew.store.group_of_crewmate(&id);
    let new_triggers = triggers
        .into_iter()
        .map(|mut v| {
            if let (Some(authors), Some(kind)) = (&group_authors, v.get_mut("kind")) {
                triggers::fill_default_authors(kind, authors);
            }
            // A client from before the limits drops the fields it does not know, so an edit that mentions none of them
            // leaves the stored ones alone; a client that means to clear one sends it as `null`.
            let mentions_limits = GATE_KEYS.iter().any(|k| v.get(k).is_some());
            // `max_queued`, `read_only`, `actions` and `card_timeout_minutes` came after the editors that send the first four every
            // time (null for one that is not set), so each is kept unless it is named, even when they are.
            let named: Vec<&str> = LATER_GATE_KEYS
                .into_iter()
                .filter(|k| v.get(k).is_some())
                .collect();
            if let Some(o) = v.as_object_mut() {
                o.retain(|k, val| !(GATE_KEYS.contains(&k.as_str()) && val.is_null()));
            }
            // The session rule is not a limit but travels the same way: an editor from before it does not send it, and an edit
            // that does not mention it keeps what is stored; `null` clears it (the automation follows its crewmate again).
            let mentions_session = v.get("session").is_some();
            let mut t: Trigger =
                serde_json::from_value(v).map_err(|e| format!("invalid trigger: {e}"))?;
            if let Some(ot) = old_triggers.iter().find(|ot| ot.id == t.id) {
                if !mentions_session {
                    t.session = ot.session;
                }
                if !mentions_limits {
                    t.gate = ot.gate.clone();
                } else {
                    if !named.contains(&"max_queued") {
                        t.gate.max_queued = ot.gate.max_queued;
                    }
                    if !named.contains(&"read_only") {
                        t.gate.read_only = ot.gate.read_only;
                    }
                    if !named.contains(&"actions") {
                        t.gate.actions = ot.gate.actions;
                    }
                    if !named.contains(&"card_timeout_minutes") {
                        t.gate.card_timeout_minutes = ot.gate.card_timeout_minutes;
                    }
                }
            }
            // `actions: true` is what an absent one means: stored as absent, so it is no limit to keep.
            if t.gate.actions == Some(true) {
                t.gate.actions = None;
            }
            // Validate what is new or changed; a trigger kept as it is stays (see `set_routines`).
            let unchanged = old_triggers.iter().any(|ot| {
                ot.id == t.id
                    && ot.tz == t.tz
                    && ot.gate == t.gate
                    && serde_json::to_value(&ot.kind).ok() == serde_json::to_value(&t.kind).ok()
            });
            let session_changed = old_triggers
                .iter()
                .find(|ot| ot.id == t.id)
                .is_none_or(|ot| ot.session != t.session);
            if let (true, Some(mode)) = (session_changed, t.session) {
                crate::crew::runner::session_check(
                    crewmate.engine.as_ref().map(|e| e.kind.as_str()),
                    mode,
                )?;
                // Only a GitHub event is about an issue or pull request: any other automation has no subject to carry on.
                if mode == crate::crew::store::SessionMode::PerSubject
                    && !matches!(t.kind, TriggerKind::Github { .. })
                {
                    return Err("session per_subject needs an automation that starts from GitHub events (an issue or pull request is its subject): use fresh or continue here".into());
                }
            }
            if !unchanged {
                // Validate tz before anything else.
                if let Some(tz_str) = &t.tz {
                    schedule::validate_tz(tz_str)?;
                }
                triggers::validate_trigger(&t)?;
                // A GitHub automation names a repository of the group (#806).
                if let Some(g) = &group
                    && let Some(outside) = g.outside(None, std::slice::from_ref(&t))
                {
                    return Err(super::groups::project_outside(g, &outside).into());
                }
            }
            // Preserve last_fired of an existing trigger with the same id;
            // baseline new schedule/interval triggers so first fire is on-schedule.
            if let Some(existing) = old_triggers.iter().find(|ot| ot.id == t.id) {
                t.last_fired = existing.last_fired;
            } else {
                match &t.kind {
                    TriggerKind::Schedule { .. } | TriggerKind::Interval { .. } => {
                        t.last_fired = Some(baseline_now);
                    }
                    _ => {}
                }
            }
            Ok(t)
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    crewmate.triggers = new_triggers;
    hub.crew
        .store
        .save_crewmate(&crewmate)
        .map_err(|e| format!("save_crewmate: {e}"))?;
    // The whole list goes in: a trigger is what lets text from outside start a task, so what it allows
    // (authors, allow_auto) is exactly what an audit has to show. Webhook tokens are secrets of a kind:
    // only their presence is kept.
    hub.crew.audit.record(
        Some(&id),
        "config_changed",
        json!({
            "field": "triggers",
            "from": audit_triggers(&old_triggers),
            "to": audit_triggers(&crewmate.triggers),
        }),
    );
    hub.broadcast(events::crewmate_updated(&id));
    // Whether the crewmate is automatic decides its SSH default (`crew::egress`): its network follows the triggers now, not
    // at the next refresh. The before-task apply computes it again from the triggers as they are, so a task never starts under
    // a stale rule even when this fails.
    if let Err(e) = crate::crew::egress::sync_blocking(hub, &id, "triggers", false) {
        // i18n-ignore: log
        eprintln!("atlas crew: egress: {e}");
    }
    Ok(json!({}))
}

/// A trigger list for the audit: webhook tokens replaced by `"[token]"`.
fn audit_triggers(list: &[Trigger]) -> Value {
    let mut v = serde_json::to_value(list).unwrap_or_default();
    for t in v.as_array_mut().into_iter().flatten() {
        if t["kind"]["token"].is_string() {
            t["kind"]["token"] = json!("[token]");
        }
    }
    v
}

/// `CrewTelegramSet`
pub(crate) fn telegram_set(hub: &Hub, token: Option<String>) -> Result<Value, String> {
    hub.crew
        .telegram
        .set_token(token)
        .map_err(|e| format!("set_token: {e}"))?;
    Ok(json!({}))
}

/// `CrewTelegramLink`
pub(crate) fn telegram_link(
    hub: &Hub,
    member: Option<String>,
) -> Result<Value, atlas_core::progress::Failure> {
    // The chat that sends the code becomes a channel of this member; none (or the owner) is the owner's, as it always was.
    let member = member.filter(|m| m != crate::crew::members::OWNER);
    if let Some(id) = &member
        && hub.crew.members.get(id).is_none()
    {
        return Err(crate::crew::members::not_found(id).into());
    }
    let code = hub.crew.telegram.start_link(member.as_deref());
    Ok(
        json!({ "code": code, "member": member.unwrap_or_else(|| crate::crew::members::OWNER.to_string()) }),
    )
}

/// `CrewTelegramStatus`: `{configured, chats}`; the token itself never leaves the server.
pub(crate) fn telegram_status(hub: &Hub) -> Result<Value, String> {
    Ok(hub.crew.telegram.status())
}

/// `CrewSettingsGet`
pub(crate) fn get(hub: &Hub) -> Result<Value, String> {
    let settings = hub.crew.store.load_crew_settings();
    Ok(json!({
        "short_replies": settings.short_replies,
        "short_replies_model": settings.short_replies_model,
        // The last reply summary of each engine: `{ok: false, error}` when its summarizer fails (a model the engine does not
        // have, a sign-in gone), which otherwise shows only as full replies (#1060).
        "summarizer": hub.crew.summaries.report(),
        "max_agents": settings.max_agents,
        "agent_memory_max": settings.agent_memory_max,
        "heavy_memory_max": settings.heavy_memory_max,
        "default_approval": settings.default_approval,
        "allow_bypass": settings.allow_bypass,
        "allow_full_bypass": settings.allow_full_bypass,
        "public_url": settings.public_url,
        "refusal_limit": settings.refusal_limit,
        "plan_hold_pct": settings.plan_hold_pct,
        // What agents run under now, or why there is no cap: asked of the helper, never assumed.
        "memory_cap": super::super::memory_cap::report(hub),
        // What every gate's run may use together (its own cgroup, outside the agents' leaves), and whether the helper applies it.
        "heavy_memory": super::super::memory_cap::heavy_report(hub),
        // What the caps of the agents that can run at once add up to, next to the machine's memory (#807).
        "memory_budget": super::super::memory_cap::budget(hub),
        // What the limited groups take of `max_agents`; the other crewmates share the rest.
        "group_slots": hub.crew.store.group_slot_sum(None),
    }))
}

/// What `crew_settings_set` carries. Every field is optional: an absent one is left as it is.
pub(crate) struct SettingsIn {
    pub short_replies: Option<bool>,
    /// `Some(None)` clears it (the default model).
    pub short_replies_model: Option<Option<String>>,
    pub max_agents: Option<usize>,
    pub agent_memory_max: Option<u64>,
    /// Bytes every heavy job may use together (at least 64 MiB); absent leaves it, `0` goes back to the computed default.
    pub heavy_memory_max: Option<u64>,
    pub default_approval: Option<String>,
    pub allow_bypass: Option<bool>,
    pub allow_full_bypass: Option<bool>,
    /// Absent leaves it, `""` clears it (webhooks off).
    pub public_url: Option<String>,
    pub refusal_limit: Option<u32>,
    /// Absent leaves it, `0` turns the rule off.
    pub plan_hold_pct: Option<u8>,
}

/// `CrewSettingsSet`
/// `origin`: who is asking (`Hub::origin_of`).
pub(crate) async fn set(hub: &Hub, input: SettingsIn, origin: &str) -> Result<Value, Failure> {
    let SettingsIn {
        short_replies,
        short_replies_model,
        max_agents,
        agent_memory_max,
        heavy_memory_max,
        default_approval,
        allow_bypass,
        allow_full_bypass,
        public_url,
        refusal_limit,
        plan_hold_pct,
    } = input;
    if plan_hold_pct.is_some_and(|p| p > 99) {
        return Err("plan_hold_pct is a percentage from 1 to 99, or 0 to turn the rule off".into());
    }
    if max_agents == Some(0) {
        return Err("max_agents must be at least 1: 0 would stop every task".into());
    }
    // The limited groups keep their slots: the server's limit never goes under what they add up to.
    if let Some(n) = max_agents {
        hub.crew
            .store
            .check_group_slots(n)
            .map_err(super::groups::failure)?;
    }
    let memory_max = agent_memory_max
        .map(super::super::memory_cap::parse_setting)
        .transpose()?;
    let heavy_max = heavy_memory_max
        .map(super::super::memory_cap::parse_heavy_setting)
        .transpose()?;
    let public_url = public_url
        .as_deref()
        .map(super::super::store::normalize_public_url)
        .transpose()?;
    // Load, change, save: the file also holds `paused`, which this command must never reset.
    let mut settings = hub.crew.store.load_crew_settings();
    if let Some(on) = short_replies {
        settings.short_replies = on;
    }
    if let Some(model) = short_replies_model {
        settings.short_replies_model = model.filter(|m| !m.trim().is_empty());
    }
    if let Some(n) = max_agents {
        settings.max_agents = n;
    }
    if let Some(m) = memory_max {
        settings.agent_memory_max = m;
    }
    if let Some(m) = heavy_max {
        settings.heavy_memory_max = m;
    }
    if let Some(p) = plan_hold_pct {
        settings.plan_hold_pct = (p > 0).then_some(p);
    }
    if let Some(allow) = allow_bypass {
        settings.allow_bypass = allow;
    }
    if let Some(allow) = allow_full_bypass {
        settings.allow_full_bypass = allow;
    }
    if let Some(n) = refusal_limit {
        settings.refusal_limit = n;
    }
    let old_url = settings.public_url.clone();
    if let Some(url) = public_url {
        settings.public_url = url;
    }
    if let Some(m) = default_approval.as_deref().map(Mode::parse).transpose()? {
        if m == Mode::Bypass && !settings.allow_bypass {
            return Err("bypass is not allowed on this crew (allow_bypass is off)".into());
        }
        if m == Mode::Full && !settings.allow_full_bypass {
            return Err(
                "full bypass is not allowed on this crew (allow_full_bypass is off)".into(),
            );
        }
        settings.default_approval = m;
    }
    // Taking Bypass (or Full bypass) off the crew also takes it off the default a new crewmate would start in.
    settings.default_approval = settings.allowed(settings.default_approval);
    hub.crew
        .store
        .save_crew_settings(&settings)
        .map_err(|e| format!("save_crew_settings: {e}"))?;
    if !settings.allow_bypass || !settings.allow_full_bypass {
        super::super::approval::revoke_bypass(hub, origin);
    }
    hub.crew.agent_slots.set_limit(settings.max_agents);
    // The cap depends on both numbers: the helper rewrites memory.max of the agents that run.
    let cap = super::super::memory_cap::apply(hub);
    // The webhook follows the URL: what was verified under the old one is forgotten and GitHub is told the new one.
    // The setting is saved either way; a failure to tell GitHub is said in the reply and retried by the
    // reconciliation loop.
    let mut webhook_error = None;
    if settings.public_url != old_url {
        hub.crew.audit.record(
            None,
            "github_webhook_url_set",
            json!({"url": settings.public_url}),
        );
        webhook_error = hub
            .crew
            .github_app
            .webhook_url_changed(settings.public_url.as_deref())
            .await
            .err();
    }
    Ok(json!({
        "memory_cap": cap,
        "heavy_memory": super::super::memory_cap::heavy_report(hub),
        "default_approval": settings.default_approval,
        "allow_bypass": settings.allow_bypass,
        "allow_full_bypass": settings.allow_full_bypass,
        "public_url": settings.public_url,
        "refusal_limit": settings.refusal_limit,
        "plan_hold_pct": settings.plan_hold_pct,
        "webhook_error": webhook_error,
    }))
}

/// `EngineLimits`
pub(crate) fn engine_limits() -> Result<Value, String> {
    Ok(json!({
        "message": "no machine-readable quota or rate-limit information is exposed by any supported engine CLI",
        "limits": {}
    }))
}

/// `CrewmateLimitsSet`: what one crewmate may use, `crew/<id>/limits.json` (#807). `memory_max` of `0` takes the
/// limit off (the group's, then the server's cap apply); a value no agent could run under is refused. Replies with
/// the crewmate as `crewmate_list` shows it.
pub(crate) async fn set_limits(
    hub: &Hub,
    id: &str,
    memory_max: Option<u64>,
    concurrency: Option<usize>,
    max_queued: Option<usize>,
    rates: super::resources::RatesIn,
    containers: Option<bool>,
) -> Result<Value, Failure> {
    let store = &hub.crew.store;
    let crewmate = store
        .load_crewmate(id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let rates = rates.check("")?;
    let memory = memory_max
        .map(super::super::memory_cap::parse_setting)
        .transpose()
        .map_err(|e| invalid_argument("memory_max", "invalid", e))?;
    // `0` takes it off (one task at a time).
    let tasks = match concurrency {
        None => None,
        Some(0) => Some(None),
        Some(n) if n > MAX_CONCURRENCY => {
            return Err(invalid_argument(
                "concurrency",
                "invalid",
                format!("concurrency must be at most {MAX_CONCURRENCY}"),
            )
            .into());
        }
        Some(n) => Some((n > 1).then_some(n)),
    };
    // `0` takes it off (the default cap applies).
    let queued = match max_queued {
        None => None,
        Some(0) => Some(None),
        Some(n) if n > MAX_QUEUE_CAP => {
            return Err(invalid_argument(
                "max_queued",
                "invalid",
                format!("max_queued must be at most {MAX_QUEUE_CAP}"),
            )
            .into());
        }
        Some(n) => Some(Some(n)),
    };
    // Containers are the crewmate's own rootless Docker, started by the containers unit: a server without it (or without
    // per-crewmate users) cannot honour the setting, which would only make every task of the crewmate fail. Turning them off is
    // always allowed.
    if containers == Some(true)
        && let Some(why) = super::super::containers::refusal(hub)
    {
        return Err(invalid_argument("containers", "invalid", why).into());
    }
    // Several tasks at once run in a write sandbox that the crewmate's Docker daemon is outside of: one or the other (#1004).
    let now = store.crewmate_limits(id);
    let (tasks_after, containers_after) = (
        tasks.map_or(now.tasks_at_once(), |t| t.unwrap_or(1)),
        containers.unwrap_or(now.containers == Some(true)),
    );
    if tasks_after > 1 && containers_after && store.isolated(id).is_some() {
        let field = if containers == Some(true) {
            "containers"
        } else {
            "concurrency"
        };
        return Err(invalid_argument(
            field,
            "invalid",
            super::super::containers::EXCLUDED_BY_SANDBOX,
        )
        .into());
    }
    // Several tasks at once are confined by the helper's write sandbox: a server that cannot offer it does not run them side by side (#1004).
    if tasks.is_some_and(|t| t.is_some())
        && store.isolated(id).is_some()
        && let Some(why) = super::super::runner::tree::confinement_missing(hub, id).await
    {
        return Err(invalid_argument("concurrency", "invalid", why).into());
    }
    // Each task works in a worktree of the crewmate's clone: a folder or no project has none to give.
    if tasks.is_some_and(|t| t.is_some())
        && !matches!(
            crewmate.project,
            Some(super::super::store::ProjectRef::Git { .. })
        )
    {
        return Err(invalid_argument(
            "concurrency",
            "invalid",
            "several tasks at once need a crewmate with a Git project: each works in its own worktree",
        )
        .into());
    }
    let (before, after) = store
        .update_crewmate_limits(id, |l| {
            if let Some(m) = memory {
                l.memory_max = m;
            }
            if let Some(t) = tasks {
                l.concurrency = t;
            }
            if let Some(q) = queued {
                l.max_queued = q;
            }
            if let Some(v) = rates.cpu_max_pct {
                l.cpu_max_pct = v;
            }
            if let Some(v) = rates.io_read_bps_max {
                l.io_read_bps_max = v;
            }
            if let Some(v) = rates.io_write_bps_max {
                l.io_write_bps_max = v;
            }
            if let Some(v) = rates.heavy_hold_minutes {
                l.heavy_hold_minutes = v;
            }
            if let Some(c) = containers {
                l.containers = Some(c).filter(|c| *c);
            }
        })
        .map_err(|e| format!("limits: {e}"))?;
    for (field, from, to) in [
        (
            "cpu_max_pct",
            json!(before.cpu_max_pct),
            json!(after.cpu_max_pct),
        ),
        (
            "io_read_bps_max",
            json!(before.io_read_bps_max),
            json!(after.io_read_bps_max),
        ),
        (
            "io_write_bps_max",
            json!(before.io_write_bps_max),
            json!(after.io_write_bps_max),
        ),
        (
            "heavy_hold_minutes",
            json!(before.heavy_hold_minutes),
            json!(after.heavy_hold_minutes),
        ),
        (
            "memory_max",
            json!(before.memory_max),
            json!(after.memory_max),
        ),
        (
            "concurrency",
            json!(before.concurrency),
            json!(after.concurrency),
        ),
        (
            "max_queued",
            json!(before.max_queued),
            json!(after.max_queued),
        ),
        (
            "containers",
            json!(before.containers.unwrap_or(false)),
            json!(after.containers.unwrap_or(false)),
        ),
    ] {
        if from != to {
            hub.crew.audit.record(
                Some(id),
                "config_changed",
                json!({"field": field, "from": from, "to": to}),
            );
        }
    }
    if before.containers == Some(true) && after.containers.is_none() {
        // Turned off: its daemon and every container end now.
        super::super::containers::stop(hub, id, "turned off").await;
    }
    if before != after {
        // A leaf that exists is rewritten at once (the cap is per task slot, so concurrency moves it too).
        super::super::memory_cap::apply_async(hub, Some(id)).await;
        // More tasks may run now.
        hub.crew.agent_slots.wake();
        super::super::runner::limits_changed(hub, id);
        hub.broadcast(events::crewmate_updated(id));
    }
    Ok(super::crewmates::crewmate_json(hub, crewmate))
}
