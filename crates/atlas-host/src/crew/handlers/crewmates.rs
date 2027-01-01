//! Commands on one crewmate's definition: list, create, update, delete.

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::super::actor::Actor;
use super::super::approval::owner_only;
#[cfg(unix)]
use super::super::spawn::provision::ProvClient;
use super::super::spawn::validate::check_cwd;
use super::super::store::org::OrgSnapshot;
use super::super::store::{
    CrewmateLook, EngineConfig, Mode, ProjectRef, SessionMode, TaskState, TriggerKind,
};
use super::super::{Crewmate, events, now_s, pane, profile, project, runner, schedule, triggers};
use crate::paths;
use crate::server::Hub;
use atlas_core::progress::Failure;

/// `crew.project.folder_outside`: `path` is a folder project of a crewmate that runs as its own Linux user, outside the
/// crewmate's directory, where the spawn helper starts it only (`check_cwd`).
pub(crate) const FOLDER_OUTSIDE: &str = "crew.project.folder_outside";

pub(crate) fn folder_outside(path: &str) -> Coded {
    Coded::new(
        FOLDER_OUTSIDE,
        json!({"path": path}),
        format!(
            "{path} is a folder outside the crewmate's own directory: a crewmate that runs as its own user can only work in a git project or in a folder inside its own directory; give it a git URL"
        ),
    )
}

/// A folder project of crewmate `id`: on a crew server where each crewmate runs as its own user the helper starts it only
/// inside its directory (the rule is the helper's, `check_cwd`), so a folder anywhere else would fail every task. A git
/// project is cloned into that directory and a server without isolation has no such rule.
pub(crate) fn check_folder(hub: &Hub, id: &str, project: Option<&ProjectRef>) -> Result<(), Coded> {
    let (Some(ProjectRef::Path { path }), Some(iso)) = (project, hub.crew.store.isolated(id))
    else {
        return Ok(());
    };
    let inside = iso
        .dir()
        .to_str()
        .is_some_and(|dir| check_cwd(path, dir).is_ok());
    if inside {
        Ok(())
    } else {
        Err(folder_outside(path))
    }
}

// ── what both create and update check ────────────────────────────────────────

/// A crewmate's name: 1–40 characters once trimmed.
fn valid_name(name: &str) -> Result<String, String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("name must be 1–40 characters".into());
    }
    Ok(name)
}

fn check_role(role: &str) -> Result<(), String> {
    if role.chars().count() > 2000 {
        return Err("role must be ≤ 2000 characters".into());
    }
    Ok(())
}

fn check_agent(agent: &str) -> Result<(), String> {
    if atlas_core::agents::get(agent).is_none() {
        return Err(format!("unknown agent '{agent}'"));
    }
    Ok(())
}

/// The permission mode named on the wire (`ask`, `edits`, `bypass`, `full`, or the legacy `auto`), or the one a crewmate
/// starts in when none is named: the crew's `default_approval`, or `bypass` for an engine that cannot ask. A
/// crewmate with an `engine` runs it headless, and `ask`/`edits` are refused for an engine with no way to ask
/// (`engine::can_ask`: `codex exec` and `opencode run` run unattended), so the setting never promises a pause
/// that cannot happen (#206). Without an engine the agent runs in a terminal and asks through its hooks.
/// `bypass` is refused when the crew does not allow it (`allow_bypass`): that includes the engines that always
/// run unattended, whose tasks the crew would then have to refuse.
pub(super) fn parse_mode(
    hub: &Hub,
    mode: Option<&str>,
    engine_kind: Option<&str>,
) -> Result<Mode, String> {
    let cannot_ask = engine_kind.is_some_and(|k| !crate::crew::engine::decides(k));
    let mode = match mode {
        Some(m) => Mode::parse(m).map_err(|_| format!("invalid approval: {m}"))?,
        None if cannot_ask => Mode::Bypass,
        None => hub.crew.store.load_crew_settings().default_approval,
    };
    if let Some(engine_kind) = engine_kind
        && cannot_ask
        && mode != Mode::Bypass
    {
        return Err(format!(
            "{engine_kind} crewmates cannot ask before a tool call; they run unattended (approval must be auto)"
        ));
    }
    let settings = hub.crew.store.load_crew_settings();
    if mode == Mode::Bypass && !settings.allow_bypass {
        return Err("bypass is not allowed on this crew".into());
    }
    Ok(mode)
}

/// A crewmate definition as JSON for a client: the stored fields plus the legacy `approval`.
fn crewmate_value(c: &Crewmate) -> Result<Value, String> {
    let mut v = serde_json::to_value(c).map_err(|e| e.to_string())?;
    v["approval"] = json!(c.mode.legacy());
    v["spoken_replies"] = json!(c.spoken_replies);
    if let Some(key) = crate::crew::approval::project_key_of(c) {
        v["project_key"] = json!(key);
    }
    Ok(v)
}

/// What a client reads of a crewmate's engine (`crewmate_list`): its kind and what the owner set (model, thinking level, model
/// roles, compaction threshold), `observed` (what the engine last said it ran the session at: omp's `get_state`), and
/// `effective`: the setting when there is one, else what was observed (what the next turn runs at is the setting, which every
/// turn applies to the session it runs in, a resumed one too). `thinking_levels` are the words the engine takes.
fn engine_json(hub: &Hub, id: &str, engine: &EngineConfig) -> Value {
    let mut v = json!({"kind": engine.kind});
    if let Some(m) = &engine.model {
        v["model"] = json!(m);
    }
    if let Some(t) = &engine.settings.thinking {
        v["thinking"] = json!(t);
    }
    if !engine.settings.model_roles.is_empty() {
        v["model_roles"] = json!(engine.settings.model_roles);
    }
    if let Some(n) = engine.settings.compaction_threshold_tokens {
        v["compaction_threshold_tokens"] = json!(n);
    }
    if let Some(a) = &engine.settings.accounts {
        v["accounts"] = json!(a);
    }
    let levels = crate::crew::engine::settings::thinking_levels(&engine.kind);
    if !levels.is_empty() {
        v["thinking_levels"] = json!(levels);
    }
    let seen = hub.crew.store.load_engine_observed(id).unwrap_or_default();
    let mut effective = json!({});
    if let Some(t) = engine.settings.thinking.as_ref().or(seen.thinking.as_ref()) {
        effective["thinking"] = json!(t);
    }
    if let Some(m) = engine.model.as_ref().or(seen.model.as_ref()) {
        effective["model"] = json!(m);
    }
    if effective.as_object().is_some_and(|o| !o.is_empty()) {
        v["effective"] = effective;
    }
    if seen != Default::default() {
        v["observed"] = json!(seen);
    }
    v
}

/// A task parked on a card of any kind (`waiting_action` with its action).
fn parked(t: &crate::crew::store::Task) -> bool {
    t.state == crate::crew::store::TaskState::WaitingAction && t.action.is_some()
}

/// What a crewmate is doing, for every client: `needs_you` when it waits for the owner (a tool approval, or a task
/// parked on any card: a choice, a question, a secret, a refusal, a sign-in), else `working` while its runner holds
/// a task, else `idle`. A parked task keeps the runner held, so "working" without this check showed a crewmate that
/// waits for its owner as busy (#524: Gerente "working…" on a refused card, nothing told the owner).
pub(crate) fn crewmate_state(
    pending_approval: bool,
    parked_task: bool,
    running: bool,
) -> &'static str {
    if pending_approval || parked_task {
        "needs_you"
    } else if running {
        "working"
    } else {
        "idle"
    }
}

/// `CrewmateList`
pub(crate) fn list(hub: &Hub) -> Result<Value, String> {
    // The organization is read once for the whole list, not once per crewmate.
    let org = hub.crew.store.org_snapshot();
    let list: Vec<Value> = hub
        .crew
        .store
        .list_crewmates()
        .into_iter()
        .map(|b| crewmate_json_in(hub, b, Some(&org)))
        .collect();
    let mut v = json!({ "crewmates": list, "paused": hub.crew.is_paused() });
    // A crew server is always on; a person's own computer says it is not, and when it last was off.
    if !hub.crew_host {
        v["host"] = crate::crew::place::state(&hub.dir);
    }
    Ok(v)
}

/// One crewmate as every client reads it (`crewmate_list`, and the reply of `crewmate_set_approval`).
pub(crate) fn crewmate_json(hub: &Hub, b: Crewmate) -> Value {
    crewmate_json_in(hub, b, None)
}

/// [`crewmate_json`] with the organization already read (`list` reads it once for every crewmate).
fn crewmate_json_in(hub: &Hub, b: Crewmate, org: Option<&OrgSnapshot>) -> Value {
    {
        let active = hub.crew.runners.active_tasks(&b.id);
        let running_task = active.first().cloned();
        let held: Vec<Value> = hub
            .agents
            .pending_approvals()
            .into_iter()
            .filter(|v| {
                v["pane_key"]
                    .as_str()
                    .is_some_and(|pk| pane::is_pane_of(pk, &b.id))
            })
            .collect();
        let pending_approval = held.first().cloned();
        // The card a task is parked on (a guard refused it, a UI task owes captures, a question, a secret, a
        // sign-in): the task whose runner is held, else the newest parked one.
        let waiting = hub
            .crew
            .runners
            .running_tasks(&b.id)
            .iter()
            .find_map(|id| hub.crew.store.task(&b.id, id).filter(parked))
            .or_else(|| {
                hub.crew
                    .store
                    .read_tasks(&b.id, 20)
                    .into_iter()
                    .rev()
                    .find(parked)
            });
        let state = crewmate_state(
            pending_approval.is_some(),
            waiting.is_some(),
            running_task.is_some(),
        );
        let queued = hub.crew.runners.queue_len(&b.id);
        let last: Option<Value> = {
            let tasks = hub.crew.store.read_tasks(&b.id, 1);
            tasks.first().map(|t| {
                // A crewmate blocked on its own `ask_user` question shows that question: it is what the owner has to
                // answer, and the task has no result yet (the preview fell back to the prompt that led to the question).
                let ask_question = t
                    .ask
                    .as_ref()
                    .filter(|a| a.answered.is_none())
                    .map(|a| a.question.as_str());
                let text: String = ask_question
                    .or(t.result.as_deref())
                    .or(t.error.as_deref())
                    .unwrap_or(&t.prompt)
                    .chars()
                    .take(140)
                    .collect();
                // `ts` is when the task was created; `finished_at` (absent until it ends) is when its reply arrived,
                // which is what a client compares with what its owner last read.
                let mut last = json!({
                    "text": text,
                    "state": t.state,
                    "ts": t.ts,
                });
                if let Some(f) = t.finished_at {
                    last["finished_at"] = json!(f);
                }
                last
            })
        };
        let mut v = json!({
            "id": b.id,
            "name": b.name,
            "role": b.role,
            "agent": b.agent,
            // `mode` is the permission mode; `approval` stays for clients from before the modes: `auto`
            // exactly when `mode` is `bypass`.
            "mode": b.mode,
            "approval": b.mode.legacy(),
            "spoken_replies": b.spoken_replies,
            // `fresh`, `continue` or `per_subject`: whether its tasks start a conversation of their own (#1063, #1323).
            "session": b.session,
            "state": state,
            "queued": queued,
            // `active`, `paused` or `archived` (`status.json`): this crewmate only, apart from the server's `paused`.
            "status": hub.crew.store.crewmate_status(&b.id).as_str(),
        });
        if let Some(task_id) = running_task {
            let pane_key = pane::key(&b.id, &task_id);
            v["running_task"] = json!({ "id": task_id, "pane": pane_key });
        }
        // Several tasks at once (`concurrency` above 1, #802): all of them, oldest first, as `running_task` is.
        if active.len() > 1 {
            v["running_tasks"] = json!(
                active
                    .iter()
                    .map(|t| json!({ "id": t, "pane": pane::key(&b.id, t) }))
                    .collect::<Vec<_>>()
            );
        }
        if let Some(pa) = pending_approval {
            v["pending_approval"] = pa;
        }
        // Calls held at once: a client counts them and shows them in the order of the run's events.
        if held.len() > 1 {
            v["pending_approvals"] = json!(held);
        }
        if let Some(look) = &b.look {
            v["look"] = json!(look);
        }
        if let Some(l) = last {
            v["last"] = l;
        }
        // A task parked on a card (a guard refused it, a UI task owes captures, a question): the
        // phone's "Captain's call" shows it with the agent's captures. Only the agent's images are
        // listed (the owner's own are under their prompt), as records: the bytes are fetched.
        if let Some(t) = &waiting {
            let agent: Vec<_> = t
                .attachments
                .iter()
                .filter(|a| a.source == crate::crew::attachments::SOURCE_AGENT)
                .collect();
            v["waiting_task"] = json!({
                "id": t.id,
                "action": t.action.as_ref().map(crate::crew::store::TaskAction::to_client),
                "result": t.result,
                "attachments": agent,
            });
        }
        // Its repository's one name: what a client matches its own projects against.
        if let Some(key) = crate::crew::approval::project_key_of(&b) {
            v["project_key"] = json!(key);
        }
        // The crew group it is in; absent for the default group (a client from before groups ignores it).
        if let Some(group) = hub.crew.store.group_of(&b.id) {
            v["group"] = json!(group);
        }
        // The one that takes what names no crewmate in its group (#1259): present on that one crewmate only.
        if hub.crew.store.is_first_mate(&b.id) {
            v["first_mate"] = json!(true);
        }
        // Where it sits (#698): its team, its manager and its charter; absent while it has none of them.
        let place = org.map_or_else(|| hub.crew.store.org_of(&b.id), |o| o.org(&b.id));
        if !place.is_empty() {
            v["org"] = json!(place);
        }
        // How big its memory file is against the 64 KiB it should stay under, and its archive (#1066).
        v["memory"] = crate::crew::memory::report(hub, &b.id);
        // What this crewmate may use on its own (`limits.json`, #807); absent while it has no limit of its own.
        let limits = hub.crew.store.crewmate_limits(&b.id);
        if limits.memory_max.is_some()
            || limits.concurrency.is_some()
            || limits.max_queued.is_some()
            || limits.rates() != Default::default()
            || limits.containers.is_some()
        {
            let mut l = json!({});
            if let Some(m) = limits.memory_max {
                l["memory_max"] = json!(m);
            }
            if let Some(n) = limits.concurrency {
                l["concurrency"] = json!(n);
            }
            if let Some(n) = limits.max_queued {
                l["max_queued"] = json!(n);
            }
            // CPU, disk and heavy-job limits of its own (cap `crew_resources`, #710).
            if let Some(n) = limits.cpu_max_pct {
                l["cpu_max_pct"] = json!(n);
            }
            if let Some(n) = limits.io_read_bps_max {
                l["io_read_bps_max"] = json!(n);
            }
            if let Some(n) = limits.io_write_bps_max {
                l["io_write_bps_max"] = json!(n);
            }
            if let Some(n) = limits.heavy_hold_minutes {
                l["heavy_hold_minutes"] = json!(n);
            }
            if let Some(c) = limits.containers {
                l["containers"] = json!(c);
            }
            v["limits"] = l;
        }
        if let Some(engine) = &b.engine {
            let approval_supported = crate::crew::engine::decides(&engine.kind);
            v["engine"] = engine_json(hub, &b.id, engine);
            v["approval_supported"] = json!(approval_supported);
        }
        // A warning for clients: this crewmate's engine cannot ask and the crew lets tasks that are not the owner's
        // run on it anyway (`allow_unattended_engines`, #687). Absent otherwise.
        if crate::crew::runner::unattended::warns(hub, &b) {
            v["unattended_engine"] = json!(true);
        }
        // A codex that does not run in a sealed home of hostd's (a server updated without the root helper that makes it):
        // its tasks that are not the owner's wait for the A3 opt-in. Absent otherwise.
        if crate::crew::engine::sealed_home::is_sealed(hub, &b) == Some(false) {
            v["engine_unsealed"] = json!(true);
        }
        // A warning for clients: this crewmate runs as the crew user, so a hook call is tied to a task only by a token
        // that ends with it (`task_hooks`, #1091), not by the kernel (`hook_binding`): a task can read a sibling's.
        // Absent for a crewmate with a Linux user of its own.
        if hub.crew.store.isolated(&b.id).is_none() {
            v["hook_task_unbound"] = json!(true);
        }
        // What it may spend per day and per task, what it used today, and whether a daily limit is used up
        // (`over_budget`); absent for a crewmate nothing limits (`crew::budget`, #692).
        if let Some(budget) = crate::crew::budget::list_value(hub, &b, crate::crew::budget::now()) {
            if budget["over"].as_array().is_some_and(|o| !o.is_empty()) {
                v["over_budget"] = json!(true);
            }
            v["budget"] = budget;
        }
        // A warning for clients: this crewmate's omp cannot be told to load only hostd's MCP server, so a user-level
        // `atlas mcp` may add the project tools unscoped (`runner::exclusive`). Absent until its omp was asked.
        if crate::crew::runner::engine_mcp_not_exclusive(hub, &b) {
            v["engine_mcp_not_exclusive"] = json!(true);
        }
        if let Some(project) = &b.project {
            v["project"] = json!(project);
        }
        if let Some(step) = &b.setup_step {
            v["setup_step"] = json!(step);
        }
        if let Some(chat) = &b.from_chat {
            v["from_chat"] = json!(chat);
        }
        // Include triggers with computed next_fire.
        if !b.triggers.is_empty() {
            let now = now_s();
            let triggers: Vec<Value> = b
                .triggers
                .iter()
                .map(|t| {
                    let next =
                        triggers::compute_next_fire(&t.kind, t.last_fired, t.tz.as_deref(), now);
                    let mut tv = serde_json::to_value(t).unwrap_or_default();
                    tv["next_fire"] = json!(next);
                    // A cron the parser refuses (one saved under an older parser): kept as saved, never
                    // fired, and said so here for the client to show. Absent when the cron is fine.
                    if let TriggerKind::Schedule { cron } = &t.kind
                        && let Err(why) = schedule::validate_cron(cron)
                    {
                        tv["invalid"] = json!(why);
                    }
                    tv
                })
                .collect();
            v["triggers"] = json!(triggers);
        } else {
            v["triggers"] = json!([]);
        }
        // Routines are schedule triggers now (`triggers::migrate_routines`); the key stays for a client that reads it.
        v["routines"] = json!([]);
        v
    }
}

/// `CrewmateCreate`
#[allow(clippy::too_many_arguments)]
pub(crate) fn create(
    hub: &Hub,
    name: String,
    role: String,
    agent: String,
    approval: Option<String>,
    workdir: Option<String>,
    look: Option<CrewmateLook>,
    engine: Option<EngineConfig>,
    project: Option<ProjectRef>,
    setup_step: Option<String>,
    group: Option<String>,
    agui: Option<Value>,
    origin: &str,
) -> Result<Value, Failure> {
    let name = valid_name(&name)?;
    check_role(&role)?;
    // What a group's defaults give a new member (#805): only what the request leaves out, and only now.
    let group = group.filter(|g| !g.is_empty());
    let defaults = match &group {
        Some(g) => {
            let file = hub
                .crew
                .store
                .load_group(g)
                .map_err(super::groups::failure)?;
            // A member's checkout is one of its group's repositories (#806): a new one is no way around that.
            if let Some(outside) = file.outside(project.as_ref(), &[]) {
                return Err(super::groups::project_outside(&file, &outside).into());
            }
            hub.crew.store.group_defaults(g)
        }
        None => Default::default(),
    };
    let engine = match (engine, &defaults.engine) {
        (Some(mut e), Some(d)) => {
            // The same engine without a model takes the group's.
            if e.kind == d.kind && e.model.is_none() {
                e.model = d.model.clone();
            }
            // ... and its settings, when it names none of its own (#1064).
            if e.kind == d.kind && e.settings.is_empty() {
                e.settings = d.settings.clone();
            }
            Some(e)
        }
        (None, Some(d)) => Some(d.clone()),
        (e, None) => e,
    };
    if let Some(e) = &engine {
        crate::crew::engine::settings::check(e)?;
        crate::crew::engine_accounts::check_list(hub, e)?;
    }
    let from_default = approval.is_none() && defaults.mode.is_some();
    let approval = approval.or_else(|| defaults.mode.map(|m| m.as_str().to_string()));
    let mode = parse_mode(
        hub,
        approval.as_deref(),
        engine.as_ref().map(|e| e.kind.as_str()),
    )
    .map_err(|e| {
        if from_default {
            format!("the group's default mode: {e}")
        } else {
            e
        }
    })?;
    check_agent(&agent)?;
    if let Some(l) = &look {
        l.validate()?;
    }
    // A remote AG-UI agent's address is checked now, so one that would be refused makes no crewmate.
    let agui = match agui {
        None => None,
        // Where a crewmate's prompts go is the owner's choice at a desktop or a terminal: not an agent's, and not a
        // phone's (`crew_agui_engine_set` is not available to it either).
        Some(_) if origin.starts_with("crewmate:") || origin.starts_with("phone:") => {
            return Err(
                "only the owner at a desktop or a terminal chooses where a crewmate's prompts go"
                    .to_string()
                    .into(),
            );
        }
        Some(spec) => {
            if engine.as_ref().map(|e| e.kind.as_str()) != Some(crate::crew::agui::engine::KIND) {
                return Err("agui needs engine {kind: \"agui\"}".to_string().into());
            }
            Some(super::agui::spec_check(hub, &spec)?)
        }
    };
    let id = paths::new_id();
    check_folder(hub, &id, project.as_ref())?;
    // Its own Linux user and directories come first: a crewmate that cannot be isolated is not made
    // (a definition whose every task fails is worse than a clear refusal now).
    provision(hub, &id)?;
    if let Some(ref wd) = workdir {
        // tree-access: the operator's own workdir from his request, never a crewmate's word
        std::fs::create_dir_all(wd).map_err(|e| format!("cannot create workdir: {e}"))?;
    }
    let crewmate = Crewmate {
        id: id.clone(),
        name,
        role,
        agent,
        workdir,
        mode,
        routines: vec![],
        triggers: vec![],
        look,
        engine,
        project,
        setup_step,
        short_replies: None,
        spoken_replies: false,
        created_at: now_s(),
        name_changed_at: None,
        from_chat: None,
        session: Default::default(),
    };
    if let Err(e) = hub.crew.store.save_crewmate(&crewmate) {
        // Do not leave an account behind for a crewmate that was never saved.
        let _ = deprovision(hub, &id, true);
        return Err(format!("save_crewmate: {e}").into());
    }
    let _ = hub.crew.store.write_memory(&id, "");
    // codex's and opencode's configuration directories are rendered now, so the crewmate is sealed before its first task and
    // the list does not warn about a directory nobody has made yet.
    crate::crew::engine::sealed_home::prepare(hub, &crewmate);
    if let Some(a) = agui
        && let Err(e) = super::agui::spec_apply(hub, &id, a, origin)
    {
        // The same as a crewmate that was never saved: no half-made one is left behind.
        let _ = deprovision(hub, &id, true);
        let _ = hub.crew.store.delete_crewmate_dir(&id);
        return Err(e.into());
    }
    if let Some(g) = &group {
        let placed = hub
            .crew
            .store
            .assign_group(&id, Some(g))
            .map_err(|e| format!("crewmate {id} was created but not put in group {g}: {e}"));
        let authors = defaults
            .authors
            .as_deref()
            .map(|a| hub.crew.store.set_crewmate_authors(&id, a))
            .transpose()
            .map_err(|e| format!("crewmate {id} was created but its defaults were not kept: {e}"));
        placed?;
        authors?;
    }
    let mut created = json!({
        "id": id, "name": crewmate.name, "agent": crewmate.agent, "mode": crewmate.mode,
        "engine": crewmate.engine, "project": crewmate.project,
    });
    // Only for a crewmate made in a group: what it was given by the group's defaults.
    if let Some(g) = &group {
        created["group"] = json!(g);
        if let Some(a) = &defaults.authors {
            created["authors"] = json!(a);
        }
    }
    hub.crew.audit.record(None, "crewmate_created", created);
    if let Some(g) = &group {
        hub.broadcast(events::group_changed(g));
    }
    // The first crewmate on a repository Atlas ships a starting profile for gets its policy (#686).
    if let Some(p) = &crewmate.project {
        profile::templates::apply(hub, &crewmate.id, p, &Actor::of(hub, origin));
    }
    warm_checkout(hub, &crewmate);
    let mut v = crewmate_value(&crewmate)?;
    if let Some(g) = group {
        v["group"] = json!(g);
    }
    Ok(v)
}

/// `CrewmateUpdate`
#[allow(clippy::too_many_arguments)]
pub(crate) fn update(
    hub: &Hub,
    id: String,
    name: Option<String>,
    role: Option<String>,
    agent: Option<String>,
    approval: Option<String>,
    look: Option<CrewmateLook>,
    engine: Option<EngineConfig>,
    project: Option<Option<ProjectRef>>,
    setup_step: Option<Option<String>>,
    short_replies: Option<Option<bool>>,
    spoken_replies: Option<bool>,
    session: Option<SessionMode>,
    origin: &str,
) -> Result<Value, Failure> {
    // A crewmate edits its own name, role, look and replies; what it runs as, with what and where is the owner's.
    if approval.is_some()
        || agent.is_some()
        || engine.is_some()
        || project.is_some()
        || session.is_some()
    {
        owner_only(
            origin,
            "change a crewmate's mode, agent, engine, project or session",
        )?;
    }
    let mut crewmate = hub
        .crew
        .store
        .load_crewmate(&id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let before = crewmate.clone();
    let project_given = matches!(project, Some(Some(_)));
    if let Some(n) = name {
        let name = valid_name(&n)?;
        if name != crewmate.name {
            crewmate.name_changed_at = Some(now_s());
        }
        crewmate.name = name;
    }
    if let Some(r) = role {
        check_role(&r)?;
        crewmate.role = r;
    }
    if let Some(a) = agent {
        check_agent(&a)?;
        crewmate.agent = a;
    }
    if let Some(ap) = approval {
        // Check updated engine kind too (engine may be set in this same call).
        let effective_kind = engine
            .as_ref()
            .map(|e| e.kind.as_str())
            .or_else(|| crewmate.engine.as_ref().map(|e| e.kind.as_str()));
        crewmate.mode = parse_mode(hub, Some(&ap), effective_kind)?;
    }
    if let Some(l) = look {
        l.validate()?;
        crewmate.look = Some(l);
    }
    if let Some(mut e) = engine {
        crate::crew::engine::settings::check(&e)?;
        crate::crew::engine_accounts::check_list(hub, &e)?;
        // A client that does not know `accounts` sends the engine without it: the same engine keeps its list. An empty list
        // (sent by a client that does) clears it.
        match (&e.settings.accounts, &crewmate.engine) {
            (None, Some(old)) if old.kind == e.kind => {
                e.settings.accounts = old.settings.accounts.clone()
            }
            (Some(l), _) if l.is_empty() => e.settings.accounts = None,
            _ => {}
        }
        crewmate.engine = Some(e);
    }
    match project {
        // `null`: unlink. The crewmate keeps working without a project, as one created without it does.
        Some(None) => crewmate.project = None,
        Some(Some(p)) => {
            // A folder must exist on this computer now, not fail every later task ("Something else" was saved as
            // a folder by the setup once). The same check project::prepare runs before each task.
            if let ProjectRef::Path { path } = &p {
                project::prepare_path(path).map_err(|e| format!("project folder {path}: {e}"))?;
            }
            check_folder(hub, &crewmate.id, Some(&p))?;
            // A member's checkout is one of its group's repositories (#806). A folder names no repository.
            if let Some(g) = hub.crew.store.group_of_crewmate(&crewmate.id)
                && let Some(outside) = g.outside(Some(&p), &[])
            {
                return Err(super::groups::project_outside(&g, &outside).into());
            }
            crewmate.project = Some(p);
        }
        None => {}
    }
    // Outer Some = caller wants to change setup_step; inner None = clear it.
    if let Some(step) = setup_step {
        crewmate.setup_step = step;
    }
    if let Some(sr) = short_replies {
        crewmate.short_replies = sr;
    }
    if let Some(sp) = spoken_replies {
        crewmate.spoken_replies = sp;
    }
    if let Some(mode) = session {
        crate::crew::runner::session_check(
            crewmate.engine.as_ref().map(|e| e.kind.as_str()),
            mode,
        )?;
        crewmate.session = mode;
    }
    hub.crew
        .store
        .save_crewmate(&crewmate)
        .map_err(|e| format!("save_crewmate: {e}"))?;
    audit_changes(hub, &before, &crewmate);
    hub.crew
        .audit
        .profile_changed(&id, &before, &crewmate, &Actor::of(hub, origin));
    // Sending the project again is how a crewmate given its repository before profiles gets its starting policy.
    if project_given && let Some(p) = &crewmate.project {
        profile::templates::apply(hub, &crewmate.id, p, &Actor::of(hub, origin));
    }
    if before.mode != crewmate.mode {
        super::super::approval::mode_changed(hub, &crewmate, before.mode, origin);
    }
    // Notify connected clients that the crewmate changed.
    hub.broadcast(events::crewmate_updated(&crewmate.id));
    warm_checkout(hub, &crewmate);
    Ok(crewmate_value(&crewmate)?)
}

/// How long delete waits for a cancelled turn to end before it removes the files anyway (the
/// store then refuses what the turn still writes).
const DELETE_WAITS: std::time::Duration = std::time::Duration::from_secs(30);

/// `CrewmateDelete`: cancel the queued and running tasks, wait for the running turn to end, take the
/// Git checkout out of the shared clone, then remove the directory. What a turn writes after that is
/// refused by the store, so `crew/<id>/` is not recreated.
pub(crate) async fn delete(hub: &Hub, id: String) -> Result<Value, String> {
    let tasks = hub.crew.store.read_tasks(&id, usize::MAX);
    for t in tasks {
        if matches!(
            t.state,
            TaskState::Queued | TaskState::Running | TaskState::WaitingAction
        ) {
            let _ = runner::cancel(hub, &hub.crew.store, &id, &t.id);
        }
    }
    // The cancelled turn ends asynchronously: its process group is killed and its last write lands.
    let waited = tokio::time::timeout(DELETE_WAITS, async {
        while hub.crew.runners.busy(&id) {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await;
    if waited.is_err() {
        // i18n-ignore: log
        eprintln!("atlas crew: delete {id}: a turn is still running after {DELETE_WAITS:?}");
    }
    // What it told its team or its crew goes back to the owner while its secrets are still there to scrub with.
    super::super::knowledge::writer_removed(hub, &id, super::super::knowledge::WRITER_DELETED);
    let name = hub.crew.store.load_crewmate(&id).ok().map(|c| c.name);
    // The last line of its audit goes into the crew-wide line that says it was deleted: an export taken before the
    // deletion still binds to what came after, and a client that pinned the log can tell a deletion from a removal.
    let audit_head = hub
        .crew
        .audit
        .head(&hub.crew.audit.path(Some(&id)))
        .map(|h| json!({"seq": h.seq, "hash": h.hash}));
    let group = hub.crew.store.group_of(&id);
    // An isolated crewmate's checkout is a full clone in its own directory: it goes with the Linux user
    // (`deprovision`, purge), not out of a shared clone's worktree list.
    if hub.crew.store.isolated(&id).is_none()
        && let Err(e) = project::remove_checkout(&hub.crew.dir, &id).await
    {
        // i18n-ignore: log
        eprintln!("atlas crew: delete {id}: checkout not fully removed: {e}");
    }
    // Its container daemon and containers end first: they are in the containers unit's cgroup tree, not the spawn helper's.
    super::super::containers::stop(hub, &id, "deleted").await;
    // The Linux user first, while the definition still exists: a failure leaves a crewmate that can be
    // deleted again, not an orphan account nobody lists.
    // Under the crewmate's egress lock: an apply that read the crewmate before this delete finishes first, and none starts
    // after (it finds the crewmate gone), so nothing writes for it, or makes its Linux user again, once it is deleted.
    hub.crew.egress.exclusive(&id, || {
        deprovision(hub, &id, true)?;
        hub.crew
            .store
            .delete_crewmate_dir(&id)
            .map_err(|e| format!("delete: {e}"))?;
        hub.crew.runners.forget(&id);
        hub.crew.egress.forget(&id);
        // Its gateway listener and container daemon (the daemon's processes ended with the user's).
        if let Some(user) = crate::crew::spawn::validate::user_for(&id) {
            hub.crew.gateways.forget(&user);
        }
        hub.crew.containers.forget(&id);
        Ok::<(), String>(())
    })?;
    hub.crew.secrets.end_crewmate(&id);
    // A deleted crewmate is nobody's first mate: no mark waits for whoever comes with the same id.
    hub.crew.store.clear_first_mate_of(&id, None);
    // What was only its own to know goes with it; what it told its team or its crew stays (`crew::knowledge`).
    hub.crew
        .knowledge
        .drop_scope(&crate::crew::knowledge::scope::Scope::Crewmate(id.clone()));
    hub.crew.knowledge.unmark(&id);
    // A rule that names it would wait for whoever comes with the same id.
    match hub.crew.policy.forget_crewmate_in_delegation(&id) {
        Ok(rules) if !rules.is_empty() => hub.crew.audit.record(
            None,
            "delegation_rules_removed",
            json!({"crewmate": id, "rules": rules}),
        ),
        Ok(_) => {}
        Err(e) => {
            // i18n-ignore: log
            eprintln!("atlas crew: delete {id}: delegation rules not removed: {e}");
        }
    }
    // The crewmate's own log goes with its directory; the crew-level one keeps that it existed and who it was.
    hub.crew.audit.record(
        None,
        "crewmate_deleted",
        json!({"id": id, "name": name, "audit_head": audit_head}),
    );
    // Its group loses a member with the directory.
    if let Some(group) = group {
        hub.broadcast(events::group_changed(&group));
    }
    // A client that keeps a cursor (`crew_sync`) hears of the removal when it asks; no push says it (the ones that do
    // not keep one read the list after their own delete).
    hub.crew
        .sync
        .note([crate::crew::sync::Key::Crewmate(id.clone())]);
    Ok(json!({}))
}

/// Create the crewmate's Linux user and directories when crewmates run as their own users; a no-op
/// without a helper (and everywhere off Unix). Blocks on the provisioning service (`useradd` and the
/// firewall reload take a moment), so it runs on a blocking thread of the runtime.
#[cfg(unix)]
fn provision(hub: &Hub, id: &str) -> Result<(), String> {
    let Some((setup, iso)) = hub.crew.store.isolation().zip(hub.crew.store.isolated(id)) else {
        return Ok(());
    };
    let client = ProvClient::at(&setup.provision_socket);
    block(|| client.provision(&iso.user))
        .map_err(|e| format!("cannot create the crewmate's Linux user {}: {e}", iso.user))
}

/// Remove the crewmate's user and, with `purge`, its directory. A no-op without a helper.
#[cfg(unix)]
fn deprovision(hub: &Hub, id: &str, purge: bool) -> Result<(), String> {
    let Some((setup, iso)) = hub.crew.store.isolation().zip(hub.crew.store.isolated(id)) else {
        return Ok(());
    };
    let client = ProvClient::at(&setup.provision_socket);
    block(|| client.deprovision(&iso.user, purge))
        .map_err(|e| format!("cannot remove the crewmate's Linux user {}: {e}", iso.user))
}

#[cfg(not(unix))]
fn provision(_hub: &Hub, _id: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(not(unix))]
fn deprovision(_hub: &Hub, _id: &str, _purge: bool) -> Result<(), String> {
    Ok(())
}

/// Run blocking `f` from a sync handler: on a multi-thread runtime that parks only this worker.
#[cfg(unix)]
pub(super) fn block<T>(f: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(f)
        }
        _ => f(),
    }
}

/// Record what an update changed on the crewmate: approval, engine, project, agent, role and name
/// (the role by length only: it is prose, not a setting). One `config_changed` per field.
fn audit_changes(hub: &Hub, before: &Crewmate, after: &Crewmate) {
    let audit = |field: &str, from: Value, to: Value| {
        if from != to {
            hub.crew.audit.record(
                Some(&after.id),
                "config_changed",
                json!({"field": field, "from": from, "to": to}),
            );
        }
    };
    audit("name", json!(before.name), json!(after.name));
    audit("agent", json!(before.agent), json!(after.agent));
    audit("mode", json!(before.mode), json!(after.mode));
    audit("engine", json!(before.engine), json!(after.engine));
    audit("session", json!(before.session), json!(after.session));
    audit("project", json!(before.project), json!(after.project));
    audit(
        "role_chars",
        json!(before.role.chars().count()),
        json!(after.role.chars().count()),
    );
    audit(
        "short_replies",
        json!(before.short_replies),
        json!(after.short_replies),
    );
    audit(
        "spoken_replies",
        json!(before.spoken_replies),
        json!(after.spoken_replies),
    );
}

/// Start checking out a Git project in the background as soon as the crewmate has it, so the first task does not wait for
/// the clone (~90 s on atlas-test-ship before). Failures are left to the task, which reports them (a private repo also
/// needs GitHub connected first). `project::prepare` serializes with a task that asks while this runs.
fn warm_checkout(hub: &Hub, crewmate: &Crewmate) {
    let Some(project @ ProjectRef::Git { .. }) = crewmate.project.clone() else {
        return;
    };
    if crate::crew::runner::prompt::revoked_for_project(hub, crewmate) {
        return;
    }
    let (id, dir) = (crewmate.id.clone(), hub.crew.dir.clone());
    let iso = hub.crew.store.isolated(&id);
    let git = crate::crew::secrets::git_for_checkout(
        hub,
        &id,
        &project::task_tree(&dir, &id, None, iso.as_ref()),
    );
    tokio::spawn(async move {
        if let Err(e) = project::prepare(&project, &id, &dir, iso, &git).await {
            // i18n-ignore: log
            eprintln!("atlas crew: checkout for {id} not ready yet: {e}");
        }
    });
}
