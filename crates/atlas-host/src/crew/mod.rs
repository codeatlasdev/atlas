//! Atlas Crew on a crew server: crewmates (an agent with a role, a look and tasks), their task
//! queues, triggers and schedules, and the channels people reach them on (the apps, Telegram, push).
//!
//! | module      | what it owns                                                                |
//! |-------------|-----------------------------------------------------------------------------|
//! | `hub`       | [`CrewHub`]: shared state, startup, restart recovery, approval forwarding   |
//! | `handlers`  | the `crewmate_*` / `crew_settings_*` commands, by what they act on          |
//! | `github`    | `crew_github_*` commands and the `gh` CLI helpers                           |
//! | `runner`    | one task at a time per crewmate: conversational engines or a terminal agent |
//! | `engine`    | the conversational engines (omp, claude, codex, opencode)                   |
//! | `attachments` | images on a task: caps, type check, storage, the agent's copy             |
//! | `store`     | on-disk definitions, task logs, secrets, usage (`<hostd dir>/crew/<id>/`)   |
//! | `journal`   | the tool calls of each task on disk, and what a restart does about the ones left open |
//! | `triggers`  | webhook, GitHub, file, service, crewmate-chain and schedule triggers        |
//! | `capture`   | the `capture` tool: real-browser screenshots of a URL, widths x themes x engines |
//! | `delegation`| delegation through hostd: `delegate`, `task_status`, `my_tasks`, the carve, the stricter policy (W2) |
//! | `knowledge` | organization memory: scoped records with provenance, the write policy, the prompt block, the owner's review (R3) |
//! | `locate`    | the `locate` tool: which route, component and selector draw a region of a screenshot |
//! | `uigate`    | the `ui_gate` tool: plan per change, rerun only failures, regression replay |
//! | `schedule`  | cron parsing and time zones: the one reading of a schedule                  |
//! | `events`    | the push events broadcast to clients                                        |
//! | `stream` | the reply of a running task as it is written: `crew_text` chunks, scrubbed, coalesced, held in memory (R12) |
//! | `sync` | a cursor over what clients are told and `crew_sync`: unchanged, a delta or a snapshot (R12) |
//! | `run_events` | typed events of a task's run (tool calls, approvals, phase, reply), numbered, stored, behind a capability (N2) |
//! | `attention` | `crew_attention`: what needs a person across every crewmate, oldest first    |
//! | `digest`    | digests and value reports from measured data: `crew_value`, the digest job, its Telegram text (R4) |
//! | `pane`      | the `crew:<crewmate>:<task>` pane key                                       |
//! | `project`   | Git/path project checkout                                                   |
//! | `profile`   | project profiles: `.atlas/crew.yaml`, policy templates, toolchain check     |
//! | `devenv`    | a crewmate's own services (project MCP tools, port offset) and the gate through the heavy queue |
//! | `mirror`    | hostd's bare mirror of a project, so a crewmate never holds the GitHub login  |
//! | `spawn`     | the root helper protocol that starts each crewmate as its own Linux user    |
//! | `notify`    | the one path every message to the owner takes, and its policy (N1)          |
//! | `telegram`, `push` | delivery channels                                                    |
//! | `mcp`       | the MCP server an engine's agent talks to (`atlas mcp --crewmate <id>`)     |
//! | `relay`     | the Mac's relay to crew servers, for Atlas Mobile (runs on the Mac)         |
//! | `toolchain` | the Rust toolchain a repository pins and the shared home that must hold it  |
//! | `voice`     | dictation: whisper.cpp or a hosted endpoint, hints, replacements, audio rules |

/// What the crew holds in memory and can read again from disk (`crate::care::health`).
pub(crate) fn drop_caches() {
    store::drop_task_indexes();
}

pub(crate) mod actor;
pub(crate) mod agui;
pub(crate) mod approval;
pub(crate) mod approval_records;
pub(crate) mod attachments;
pub(crate) mod attention;
pub(crate) mod audit;
pub(crate) mod author;
pub(crate) mod budget;
pub(crate) mod bypass;
pub(crate) mod capability;
pub mod capture;
pub(crate) mod claims;
pub(crate) mod containers;
pub(crate) mod created;
pub(crate) mod delegation;
pub mod delivery;
pub(crate) mod devenv;
pub(crate) mod digest;
pub mod dry_run;
pub(crate) mod egress;
pub mod ended;
pub(crate) mod engine;
pub(crate) mod engine_accounts;
pub(crate) mod engine_login;
pub mod eval;
pub(crate) mod events;
pub(crate) mod gateway;
pub(crate) mod github;
pub(crate) mod gitrun;
pub(crate) mod handlers;
#[cfg(unix)]
pub(crate) mod heavy_guard;
pub(crate) mod hook_binding;
pub(crate) mod journal;
pub(crate) mod knowledge;
pub(crate) mod leftovers;
pub(crate) mod members;
pub(crate) mod rails;
pub(crate) mod read_only;
pub mod refusals;
pub use audit::tool as audit_tool;
pub(crate) use handlers::audit_chain;
pub(crate) use handlers::groups;
pub(crate) use handlers::org;
mod hub;
pub mod locate;
pub mod mcp;
pub mod mcp_exec;
pub mod mcp_gate;
pub(crate) mod memory;
pub(crate) mod memory_cap;
pub(crate) mod merge_ready;
pub(crate) mod mirror;
pub(crate) mod notify;
pub(crate) mod pane;
pub mod place;
pub(crate) mod plan_usage;
pub(crate) mod policy;
pub(crate) mod presence;
pub(crate) mod proc;
pub(crate) mod profile;
pub(crate) mod project;
pub(crate) mod push;
pub mod record;
pub(crate) mod recruit;
pub mod relay;
pub(crate) mod resources;
pub(crate) mod reviewed;
pub(crate) mod routing;
pub(crate) mod run;
pub(crate) mod run_events;
mod run_files;
pub(crate) mod runner;
pub(crate) mod schedule;
pub mod secrets;
pub mod spawn;
pub(crate) mod store;
pub(crate) mod stream;
pub(crate) mod sync;
pub(crate) mod task_hooks;
pub(crate) mod telegram;
#[cfg(test)]
pub(crate) mod test_scope;
#[cfg(test)]
pub(crate) mod tests;
pub mod toolchain;
pub(crate) mod triggers;
pub mod uigate;
pub mod voice;
pub(crate) mod voice_answer;
pub(crate) mod voice_card;

use serde_json::{Value, json};

use crate::protocol::{Failure, HostCmd};
use crate::server::Hub;

pub(crate) use handlers::status::ARCHIVED as CREWMATE_ARCHIVED;
pub use store::archive::{self, ImportError, ImportReport, Manifest};

/// `atlas hostd --crew-export`: the archive of this hostd dir's crewmates (and groups, see
/// [`archive::export`]) to `out`. Reads the files directly, so it works with the daemon stopped (an
/// uninstall exports before it removes anything).
pub fn export_archive(
    dir: &std::path::Path,
    ids: &[String],
    groups: &[String],
    with_secrets: bool,
    out: &mut impl std::io::Write,
) -> anyhow::Result<Manifest> {
    archive::export(&store::CrewStore::new(dir), ids, groups, with_secrets, out)
}

/// `atlas hostd --crew-import`: the other direction. A running daemon picks the new crewmates up on its
/// next list; nothing here needs it.
pub fn import_archive(
    dir: &std::path::Path,
    input: impl std::io::Read,
    rename: bool,
) -> Result<ImportReport, ImportError> {
    archive::import(&store::CrewStore::new(dir), input, rename)
}

/// `atlas hostd --crew-capabilities`: the registry of MCP servers and grants (and, with `crewmate`, what that crewmate has),
/// read from the files directly, so it works with the daemon stopped.
pub fn capabilities_json(dir: &std::path::Path, crewmate: Option<String>) -> anyhow::Result<Value> {
    handlers::capability::list_value(
        &capability::CapabilityStore::new(dir),
        &store::CrewStore::new(dir),
        crewmate,
    )
    .map_err(|e| anyhow::anyhow!(String::from(e)))
}

pub use digest::{since_from, value_from_files};
pub use engine::gate_cli;
pub use github::app::gh_shim;
pub mod docker_shim;
pub use github::app::helper as git_credential;
pub(crate) use hub::CrewHub;
pub(crate) use push::PushToken;
pub(crate) use store::{Crewmate, Task, now_s};

/// The crew commands whose failure can carry a code (`crew.crewmate.archived`, `crew.group.project_outside`), or that
/// need to know who asked: `crewmate_task`, one crewmate's status, and the definition commands a group's repositories
/// bound (`crewmate_create`, `crewmate_update`, `crewmate_triggers_set`). The owner-only ones refuse a `crewmate:<id>`
/// connection here (`approval::owner_only`). Called from `server::answer`.
pub(crate) async fn handle_coded(
    hub: &Hub,
    cmd: HostCmd,
    origin: &str,
) -> Result<Value, atlas_core::progress::Failure> {
    use handlers::{crewmates as c, settings as s, status as st, tasks as t};
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    match cmd {
        HostCmd::CrewmateUsage { id, since } => t::usage(hub, id, since),
        HostCmd::CrewmateAttachmentPut {
            id,
            upload,
            seq,
            data_b64,
            last,
        } => t::attachment_put(hub, id, upload, seq, data_b64, last),
        HostCmd::CrewPrsReady {} => match hub.crew.hub_arc() {
            Some(h) => Ok(merge_ready::ready(&h).await),
            None => Err("the server is stopping".into()),
        },
        HostCmd::CrewPrsMerge { prs, dry_run } => {
            approval::owner_only(origin, "merge a pull request")?;
            let by = actor::Actor::of(hub, origin);
            match hub.crew.hub_arc() {
                Some(h) => Ok(merge_ready::merge(&h, &prs, dry_run, &by).await),
                None => Err("the server is stopping".into()),
            }
        }
        HostCmd::CrewmatePrWatch {
            crewmate,
            repo,
            number,
            enabled,
        } => {
            approval::owner_only(origin, "change a crewmate's triggers")?;
            merge_ready::watch(hub, &crewmate, &repo, number, enabled).await
        }
        HostCmd::CrewTelegramLink { member } => s::telegram_link(hub, member),
        HostCmd::CrewAguiSet {
            enabled,
            bind,
            port,
            cors_origins,
            allow_remote,
        } => {
            approval::owner_only(origin, "change the AG-UI endpoint")?;
            handlers::agui::set(hub, enabled, bind, port, cors_origins, allow_remote, origin)
                .map_err(Into::into)
        }
        // A crewmate's own connection never clears the count of what it was refused, nor writes to the owner again.
        HostCmd::CrewTaskUnblock { id, task, skip } => {
            approval::owner_only(origin, "answer what a task needs")?;
            refusals::unblock(hub, &id, &task, skip)
                .map(|()| serde_json::json!({}))
                .map_err(Into::into)
        }
        HostCmd::CrewmateNotifyAgain { id, task } => {
            approval::owner_only(origin, "send a task's message again")?;
            notify::again(hub, &id, &task)
                .map(|()| serde_json::json!({}))
                .map_err(Into::into)
        }
        HostCmd::CrewAguiTokenCreate {
            name,
            scopes,
            crewmates,
            trusted,
            end_users,
            end_user_streams,
            end_user_runs,
            expires_in_days,
        } => {
            approval::owner_only(origin, "create an AG-UI token")?;
            let grant = agui::tokens::Grant {
                trusted,
                end_users,
                end_user_streams,
                end_user_runs,
            };
            handlers::agui::token_create(
                hub,
                name,
                scopes,
                crewmates,
                grant,
                expires_in_days,
                origin,
            )
            .map_err(Into::into)
        }
        HostCmd::CrewAguiTokenRevoke { id } => {
            approval::owner_only(origin, "revoke an AG-UI token")?;
            handlers::agui::token_revoke(hub, &id, origin).map_err(Into::into)
        }
        HostCmd::CrewAguiEngineSet {
            id,
            url,
            auth,
            tools,
            max_history_bytes,
            state_bytes,
            idle_secs,
        } => {
            approval::owner_only(origin, "choose where a crewmate's prompts go")?;
            handlers::agui::engine_set(
                hub,
                handlers::agui::EngineSet {
                    id,
                    url,
                    auth,
                    tools,
                    max_history_bytes,
                    state_bytes,
                    idle_secs,
                },
                origin,
            )
            .map_err(Into::into)
        }
        HostCmd::CrewEngineAccountAdd {
            engine,
            label,
            api_key,
        } => engine_accounts::add(hub, origin, &engine, &label, api_key).await,
        HostCmd::CrewEngineAccountRemove { account } => {
            engine_accounts::remove(hub, origin, &account).await
        }
        HostCmd::CrewmateSetFirstMate { id, group } => {
            handlers::first_mate::set(hub, id, group, origin)
        }
        HostCmd::CrewSend {
            prompt,
            source,
            group,
            tz,
            attachments,
            ui,
            dictated,
            command_id,
        } => {
            // Like `crewmate_task`: an agent's own `atlas` run hands work to another through `delegate`, with its checks.
            if origin.starts_with("crewmate:") {
                return Err(delegation::NOT_FROM_A_CREWMATE.into());
            }
            handlers::first_mate::send(
                hub,
                prompt,
                group,
                source,
                tz,
                attachments,
                t::Marks {
                    ui,
                    dictated,
                    read_only: false,
                    follow_up_of: None,
                    route: None,
                    command_id: command_id.as_deref(),
                    by: Some(origin),
                },
            )
        }
        HostCmd::CrewmatePause { id } => st::change(hub, &id, st::Change::Pause, origin),
        HostCmd::CrewmateResume { id } => st::change(hub, &id, st::Change::Resume, origin),
        HostCmd::CrewmateArchive { id } => st::change(hub, &id, st::Change::Archive, origin),
        HostCmd::CrewmateTask {
            id,
            prompt,
            source,
            tz,
            attachments,
            ui,
            dictated,
            read_only,
            follow_up_of,
            route,
            command_id,
        } => {
            // Work for another crewmate goes through `delegate` (`crew::delegation`): the delegation policy, the depth limit,
            // the taint and the budget carve are made there, and a task sent from an agent's own `atlas` carries none of them.
            if origin.starts_with("crewmate:") {
                return Err(delegation::NOT_FROM_A_CREWMATE.into());
            }
            t::send_task(
                hub,
                id,
                prompt,
                source,
                tz,
                attachments,
                t::Marks {
                    ui,
                    dictated,
                    read_only,
                    follow_up_of: follow_up_of.as_deref(),
                    route,
                    command_id: command_id.as_deref(),
                    by: Some(origin),
                },
            )
        }
        HostCmd::CrewmateActionAnswer {
            id,
            task,
            value,
            attachments,
            command_id,
        } => t::action_answer(
            hub,
            id,
            task,
            value,
            attachments,
            command_id.as_deref(),
            origin,
        ),
        HostCmd::CrewmateAnswer {
            id,
            ask_id,
            key,
            text,
            command_id,
        } => {
            t::answer(hub, id, ask_id, key, text, command_id.as_deref(), origin).map_err(Into::into)
        }
        HostCmd::CrewmateBudgetRaise { id, command_id } => {
            t::budget_raise(hub, id, command_id.as_deref(), origin)
        }
        HostCmd::CrewDryRun {
            crewmate,
            replay,
            replay_ref,
            policy,
            triggers,
            events,
            origin: task_origin,
            prompt,
            read_only,
        } => {
            handlers::dry_run::run(
                hub,
                handlers::dry_run::Args {
                    crewmate,
                    replay,
                    replay_ref,
                    policy,
                    triggers,
                    events,
                    origin: task_origin,
                    prompt,
                    read_only,
                },
                origin,
            )
            .await
        }
        HostCmd::CrewReplays { crewmate } => handlers::dry_run::replays(hub, &crewmate, origin),
        HostCmd::CrewmateRecordingSet { id, enabled, keep } => {
            handlers::dry_run::set_recording(hub, &id, enabled, keep, origin)
        }
        HostCmd::CrewValue {
            since,
            until,
            scope,
            id,
            lookup,
        } => digest::handlers::value(hub, since, until, scope, id, lookup, origin).await,
        HostCmd::CrewDigestGet {} => digest::handlers::get(hub, origin),
        HostCmd::CrewDigestSet { digests, lookup } => {
            digest::handlers::set(hub, digests, lookup, origin)
        }
        HostCmd::CrewDigestList { limit, before } => {
            digest::handlers::list(hub, limit, before, origin)
        }
        HostCmd::CrewPolicyGet { scope, id } => handlers::policy::get(hub, scope, id, origin),
        HostCmd::CapabilityList { crewmate } => handlers::capability::list(hub, crewmate, origin),
        HostCmd::CapabilitySet {
            scope,
            id,
            set,
            remove,
            replace,
        } => handlers::capability::set(
            hub,
            &scope,
            id,
            handlers::capability::Edit {
                set,
                remove,
                replace: replace.unwrap_or(false),
            },
            origin,
        ),
        HostCmd::CrewmateCapabilitySet {
            id,
            set,
            remove,
            replace,
        } => handlers::capability::set(
            hub,
            "crewmate",
            Some(id),
            handlers::capability::Edit {
                set,
                remove,
                replace: replace.unwrap_or(false),
            },
            origin,
        ),
        HostCmd::CapabilityServerSet { definition } => {
            handlers::capability::server_set(hub, definition, origin)
        }
        HostCmd::CapabilityServerDelete { name } => {
            handlers::capability::server_delete(hub, &name, origin)
        }
        HostCmd::CrewPolicySet {
            scope,
            id,
            rules,
            notify,
            budget,
            delegation,
            allow_unattended_engines,
            grant_ttl_minutes,
            egress,
            capture_sandbox,
            approvals,
        } => handlers::policy::set(
            hub,
            scope,
            id,
            handlers::policy::Changes {
                rules,
                notify,
                budget,
                delegation,
                allow_unattended_engines,
                grant_ttl_minutes,
                egress,
                capture_sandbox,
                approvals,
            },
            origin,
        ),
        HostCmd::CrewmateLimitsSet {
            id,
            memory_max,
            concurrency,
            max_queued,
            cpu_max_pct,
            io_read_bps_max,
            io_write_bps_max,
            heavy_hold_minutes,
            containers,
        } => {
            approval::owner_only(origin, "change a crewmate's limits")?;
            s::set_limits(
                hub,
                &id,
                memory_max,
                concurrency,
                max_queued,
                handlers::resources::RatesIn {
                    cpu_max_pct,
                    io_read_bps_max,
                    io_write_bps_max,
                    heavy_hold_minutes,
                },
                containers,
            )
            .await
        }
        HostCmd::CrewResourcesSet {
            agent_cpu_max_pct,
            agent_io_read_bps_max,
            agent_io_write_bps_max,
            agent_heavy_hold_minutes,
        } => {
            handlers::resources::set(
                hub,
                handlers::resources::RatesIn {
                    cpu_max_pct: agent_cpu_max_pct,
                    io_read_bps_max: agent_io_read_bps_max,
                    io_write_bps_max: agent_io_write_bps_max,
                    heavy_hold_minutes: agent_heavy_hold_minutes,
                },
                origin,
            )
            .await
        }
        HostCmd::CrewSettingsSet {
            short_replies,
            short_replies_model,
            max_agents,
            agent_memory_max,
            heavy_memory_max,
            default_approval,
            allow_bypass,
            public_url,
            refusal_limit,
            plan_hold_pct,
        } => {
            // The crew's mode default, `allow_bypass` and slot caps bound every crewmate: not an agent's to move.
            approval::owner_only(origin, "change the crew's settings")?;
            // Where GitHub sends the App's payloads (private repos' issues and comments) is the owner's to choose at
            // the computer: a phone's scope does not reach it, like the App's own setup.
            if public_url.is_some() && origin.starts_with("phone:") {
                return Err(
                    "the public webhook URL is set on the computer, not from a phone".into(),
                );
            }
            s::set(
                hub,
                s::SettingsIn {
                    short_replies,
                    short_replies_model,
                    max_agents,
                    agent_memory_max,
                    heavy_memory_max,
                    default_approval,
                    allow_bypass,
                    public_url,
                    refusal_limit,
                    plan_hold_pct,
                },
                origin,
            )
            .await
        }
        HostCmd::CrewmateCreate {
            name,
            role,
            agent,
            approval,
            mode,
            workdir,
            look,
            engine,
            project,
            setup_step,
            group,
            agui,
        } => {
            approval::owner_only(origin, "create a crewmate")?;
            c::create(
                hub,
                name,
                role,
                agent,
                mode.or(approval),
                workdir,
                look,
                engine,
                project,
                setup_step,
                group,
                agui,
                origin,
            )
        }
        HostCmd::CrewmateUpdate {
            id,
            name,
            role,
            agent,
            approval,
            look,
            engine,
            project,
            setup_step,
            short_replies,
            spoken_replies,
            session,
        } => c::update(
            hub,
            id,
            name,
            role,
            agent,
            approval,
            look,
            engine,
            project,
            setup_step,
            short_replies,
            spoken_replies,
            session,
            origin,
        ),
        HostCmd::CrewmateTriggersSet { id, triggers } => {
            approval::owner_only(origin, "change a crewmate's triggers")?;
            s::set_triggers(hub, id, triggers)
        }
        HostCmd::CrewmateTriggerRun { id, trigger } => {
            approval::owner_only(origin, "run an automation")?;
            s::run_trigger(hub, id, trigger)
        }
        HostCmd::CrewmateRoutineSet { id, routines } => {
            approval::owner_only(origin, "change a crewmate's triggers")?;
            s::set_routines(hub, id, routines).map_err(Into::into)
        }
        HostCmd::CrewmateMemorySet { id, text } => s::set_memory(hub, id, text, origin),
        HostCmd::CrewmateMemoryArchive { id } => {
            approval::owner_only(origin, "archive a crewmate's memory")?;
            s::archive_memory(hub, id, origin)
        }
        _ => Err("not a crew command".into()),
    }
}

/// `crew_toolchain_status` and `crew_toolchain_record` (`handlers::toolchain`), for the connection that sent them.
pub(crate) fn toolchain_command(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    match cmd {
        HostCmd::CrewToolchainStatus {} => handlers::toolchain::status(hub),
        HostCmd::CrewToolchainRecord {
            channel,
            components,
            targets,
        } => handlers::toolchain::record(hub, origin, &channel, &components, &targets),
        _ => Err("not a toolchain command".into()),
    }
}

/// Route a crew `HostCmd`. Called from `server.rs handle()`.
pub(crate) async fn handle(hub: &Hub, cmd: HostCmd) -> Result<Value, String> {
    use handlers::{audit as a, crewmates as c, settings as s, tasks as t};
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    match cmd {
        HostCmd::CrewmateList {} => c::list(hub),
        HostCmd::CrewmateDelete { id } => c::delete(hub, id).await,

        HostCmd::CrewmateAttachment {
            id,
            task,
            name,
            offset,
            limit,
        } => t::attachment(hub, id, task, name, offset, limit),
        HostCmd::CrewmateTasks { id, limit } => t::tasks(hub, id, limit),
        HostCmd::CrewAttention {} => Ok(attention::read(hub)),
        HostCmd::CrewAguiEngineGet { id } => handlers::agui::engine_get(hub, &id),
        HostCmd::CrewAguiGet {} => Ok(handlers::agui::get(hub)),

        HostCmd::CrewRunSince {
            id,
            task,
            seq,
            limit,
        } => run_events::since(hub, &id, &task, seq, limit),
        HostCmd::CrewSync {
            since,
            watch,
            limit,
        } => sync::read(hub, since.as_deref(), &watch, limit),
        HostCmd::CrewTextSince {
            id,
            task,
            message,
            offset,
        } => hub
            .crew
            .streams
            .since(hub, &id, &task, message.as_deref().map(|m| (m, offset))),
        HostCmd::CrewmateCancel {
            id,
            task,
            command_id,
        } => t::cancel(hub, id, task, command_id.as_deref()),
        HostCmd::CrewAttentionDismiss { id, task } => t::attention_dismiss(hub, &id, &task),
        HostCmd::CrewmateAudit {
            id,
            since,
            limit,
            kind,
        } => a::read(hub, Some(id), since, limit, kind),
        HostCmd::CrewAudit { since, limit, kind } => a::read(hub, None, since, limit, kind),

        HostCmd::CrewmateMemory { id, archive } => s::memory(hub, id, archive),
        HostCmd::CrewTelegramSet { token } => s::telegram_set(hub, token),
        HostCmd::CrewTelegramStatus {} => s::telegram_status(hub),
        HostCmd::CrewSettingsGet {} => s::get(hub),
        HostCmd::CrewResourcesGet {} => handlers::resources::get(hub).await,
        HostCmd::CrewmateResources { id } => handlers::resources::crewmate(hub, &id).await,
        HostCmd::CrewPause {} => hub.crew.set_paused(hub, true).map(|()| json!({})),
        HostCmd::CrewResume {} => hub.crew.set_paused(hub, false).map(|()| json!({})),
        HostCmd::EngineLimits {} => s::engine_limits(),
        HostCmd::CrewPlanUsage { refresh } => plan_usage::get(hub, refresh).await,
        HostCmd::CrewEngineStatus {
            refresh,
            crewmate,
            engine,
            account,
            ready_for,
        } => {
            if let Some(id) = ready_for {
                return engine_accounts::pick::blocked(hub, &id).await;
            }
            engine_login::status(
                hub,
                refresh,
                crewmate.as_deref(),
                engine.as_deref(),
                account.as_deref(),
            )
            .await
        }

        HostCmd::CrewGithubStatus {} => github::status::status(hub).await,
        HostCmd::CrewGithubLoginStart { workflows } => github::login_start(hub, workflows).await,
        HostCmd::CrewGithubLoginPoll {} => github::login_poll(hub).await,
        HostCmd::CrewGithubLoginCancel {} => github::login_cancel(hub).await,
        HostCmd::CrewGithubLogout {} => github::logout(hub).await,
        HostCmd::CrewGithubConnectResume {} => github::connect_resume(hub),

        _ => Err("not a crew command".into()),
    }
}
