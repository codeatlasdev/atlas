//! Integration tests of the crew subsystem, by area. Each one runs a real hostd (crew server mode)
//! on a temp dir with a fake agent binary (a `/bin/sh` script, so unix only); `fixture` has the
//! shared helpers.
//!
//! | file          | what it covers                                                           |
//! |---------------|--------------------------------------------------------------------------|
//! | `tasks`       | a task from queue to done/failed/cancelled, steps, usage, JSON contracts |
//! | `capabilities` | the capability registry (#704): an owner-added MCP server, grants, the route guard, owner-only writes, taint of an external result |
//! | `capabilities_engines` | the registry against the real claude and omp (skipped when absent): the agent is shown the granted server only, an ungranted call is denied by name |
//! | `capabilities_secrets` | an external MCP server that needs a secret (#991): wrapped by `secret exec`, the value leased at start and in no file, reply or audit line; revoked or missing leaves it unrendered |
//! | `members`     | members and roles (#1254): the role table per command, a removed member cut off, who the audit names, the trailers of a task steered by two |
//! | `channels`    | results and cards per person (#1315): a chat linked to a member, a result to who asked, a card to who can answer, the first answer wins, escalation, quiet hours, `ask_user {member}`, `@Name` |
//! | `first_mate`  | the first mate (#1259): what names no crewmate goes to it (a chat's text and photo, `crew_send`), a button per crewmate when none is marked, one per group, archive/delete/move take the mark off, owner clients only |
//! | `capture`     | the `capture` tool through a real hostd with a fake runner                |
//! | `locate`      | the `locate` tool through a real hostd with a fake runner                 |
//! | `uigate`      | the `ui_gate` tool through a real hostd: plan, cache hit, regression replay |
//! | `crewmates`   | create/update, the look, caps, secrets, the `crewmate_list` contract     |
//! | `crewmate_state` | `crewmate_list`'s `state`: working, needs_you (any card), idle, and the transitions between them |
//! | `triggers`    | routines, webhooks, crewmate-chain triggers, trigger validation          |
//! | `file_watch`  | file triggers: an edited glob or prompt and a disable take effect within one rescan (#678); one change starts exactly one task (#859) |
//! | `automations` | triggers in `crewmate_list`, the `add_trigger` action                    |
//! | `projects`    | Git/path projects, checkout before the first task                        |
//! | `clean_tree`  | every task starts from a clean tree at its base; leftovers kept on a branch (#802) |
//! | `engines`     | conversational engines: sessions, secrets, approvals, omp extension      |
//! | `engine_stop` | pause, cancel and the task timeout end an engine turn and its child process |
//! | `engine_mcp`  | an omp without `--only-mcp` (#695): an owner task runs, audited once and warned; a task that is not the owner's parks on a card naming the version and the fix; two fake omp binaries |
//! | `engine_login`| `crew_engine_login` / `crew_engine_status`: sign an engine in from a phone, expired sign-ins |
//! | `engine_mcp_secret_real` | an external MCP server that needs a secret on the real claude and omp with the real atlas binary (#1101): the server gets the value, the agent never holds it (skipped without the engine or `ATLAS_REAL_BIN`; `engines-real.yml` runs it) |
//! | `recruit`     | `crew_recruit_turn`: the crewmate being recruited answers through the server's engine: the reply, what the engine was shown (locale, step, the last 16 lines), the coded failures, the fixture |
//! | `summary_health` | the reply summarizer through a real hostd: a failing one shows in `crew_settings_get` (`summarizer`) and a working one clears it (#1060) |
//! | `engine_start_dir` | a crewmate's omp starts in an empty folder and is told the project's; an older spawn helper is refused |
//! | `engine_usage_real` | the usage of a turn on the real omp (#1059): all four token counts, and `crewmate_usage` returns them (skipped without omp or `node`; `engines-real.yml` runs it) |
//! | `agui_inbound` | the `agui` engine (R9, #706) against a real hostd and an HTTP producer: a remote AG-UI agent as a crewmate, interrupts as cards and `resume`, the tools hostd runs after `decide`, the lifecycle rules, the credential, the unattended opt-in |
//! | `agui_end_users` | people outside the crew through an app (#1317): a token with `end_users`, the person on every request, a thread, limits and cards of their own, a stranger's read-only run, the audit |
//! | `agui_outbound` | the outbound AG-UI endpoint (R10, #707) through a real hostd: its own listener, tokens, scopes, the stream of a run as a verified AG-UI run, interrupts and `resume`, redaction, watch and `Last-Event-ID`, limits |
//! | `agui_real_agents` | a real LangGraph (`ag-ui-langgraph`) and a real Mastra (`@ag-ui/mastra`) agent as crewmates, ignored by default: the interrupt, the card, the resume, and LangGraph's legacy interrupt failing by name |
//! | `actions`     | `ATLAS_ACTION` parsing, `waiting_action`, GitHub login                   |
//! | `answers`     | a card takes one answer: choose, ask_user, a terminal run; the task is running after it |
//! | `approvals`   | approval prompts of a crewmate's pane                                    |
//! | `audit`       | the append-only audit: tool calls, approvals, lifecycle, config, restart  |
//! | `telegram`    | setting Telegram up from a client, the status payload                     |
//! | `payloads`    | payloads that are pure values: summarized task, the push event (Windows too) |
//! | `guards`      | the guards against the agent: refusal parks the task, override and retry |
//! | `groups`      | crew groups (#804): the commands and their codes, restart and rollback, push, audit, scopes, the fixtures |
//! | `group_config` | group instructions, secrets and defaults for new members (#805): the prompt, the env, never a secret value in a reply, audit, event or export |
//! | `group_repos` | a group's repositories (#806): updates, moves and automations outside them are refused, coded |
//! | `group_status` | `group_pause` / `group_resume` (#685): one group held, the others running, `may_start` names the group |
//! | `isolation`   | crewmates as their own Linux users (#200): create/delete, files, hooks, engines |
//! | `approval_records` | approval records bound to the action (A5, #688): the hash, `crew.approval.stale`, `approvals.jsonl`, grant time to live, a re-ask after a restart |
//! | `audit_fields` | what an audit line names (O1, #683): task, person, rule, result digest; `memory_changed` and `profile_changed` |
//! | `digest`      | digests and value reports (R4, #701): the counts, no figure the records do not hold, the cadence across restarts, quiet hours, scopes, the PR lookup, and what the engine path records (task usage, task ids, waits) |
//! | `hygiene`     | chain loops, GitHub dedupe and baseline, a delete with a turn still running |
//! | `resource_limits` | CPU, disk and heavy-job limits (#710): which setting applies, the refusals, what a server without a helper says, the older hostd, the fixture |
//! | `secrets`     | secrets as leases (R8, #705): audited reads, revoke, policy, scrub, modes, the old hostd's view, no reader outside the broker |
//! | `slot_limits` | agent slots and memory caps per group and per crewmate (#807): group busy, the coded refusal, the caps and their OOM message, the files |
//! | `concurrency` | several tasks of one crewmate at once, each in its own worktree, removed at its end (#802) |
//! | `limits`      | name/role/prompt limits (characters, not bytes)                          |
//! | `mobile_payloads` | the audit, usage, engine-limits and settings replies the phone's crew screens read |
//! | `push`        | `push_register`: the token and its relay grant, the phone's wire shape   |
//! | `crewmate_status` | `crewmate_pause` / `crewmate_resume` / `crewmate_archive`: one crewmate held, `may_start` on every start path |
//! | `pause`       | `crew_pause` / `crew_resume`: the kill switch, its persistence, its event |
//! | `restart`     | tasks in flight when hostd restarts: resumed, capped, answered, held while paused |
//! | `run_record`  | `Task::run` (#684): taint and lineage through chain triggers, `waiting_on` for a held approval and an open question, kept across a restart |
//! | `untrusted`   | text from GitHub/webhooks: author filter, quoting, no bypass flags       |
//! | `github_in`   | GitHub events to tasks: mentions, assignment, review comments, CI logs   |
//! | `github_out`  | the progress comment: created, edited (throttled), finished, failed      |
//! | `github_pr_events` | pull request events: the origin of pr_opened, ci_passed once per head commit, pr_synchronize, webhook and poll |
//! | `github_fake` | the `GithubApi` fake both of those run against                           |
//! | `github_e2e`  | a real hostd polling the fake: mention -> task -> reply -> PR link       |
//! | `github_issue_comment` | the `issue_comment` event: a reply on an issue the crewmate worked on, the window, filters, a PR's branch, poll and webhook |
//! | `github_hook_events` | GitHub webhook deliveries to tasks: the same task the poll makes, authors, the actions the poll never sees |
//! | `github_webhook` | `POST /github/webhook` through a real hostd: signature, replays, audit, polling handover, the public URL setting |
//! | `hook_fairness` | the hook server's limits shared fairly (#1174): the webhook's body budget apart from the hook calls', a crewmate's calls in flight counted by task |
//! | `github_login` | the device-flow login: a new login or a cancel ends the `gh` it started instead of leaving it waiting |
//! | `github_app`  | the GitHub App commands, the desktop fixture, the agent's git env and credential helper |
//! | `attachments` | images on tasks: stored, staged, refused, fetched, from Telegram, scopes |
//! | `structure`   | a grep guard: code that touches an isolated crewmate's tree says how it is safe |
//! | `time_contract` | cron and time zone semantics (DST included) pinned across the date-time crate swap |
//! | `old_crons`   | crons croner 2 accepted and croner 4 refuses: load, list as invalid, never fire, edits of the rest |
//! | `engine_steps` | a headless engine's task records a step and a `tool_call` audit line per tool call, pushed while it runs (#677) |
//! | `omp_approval` | omp's `ask` through the real approval extension, under omp's own handler limit and a virtual clock |
//! | `omp_failures` | an omp that fails to start or to answer ends the task with the engine's code and one clean sentence, through the runner |
//! | `omp_mcp`     | an omp crewmate calls `capture` and `ask_user` through the atlas MCP server hostd renders for it (#687) |
//! | `owner_only`  | the commands that change what a crewmate may do refuse a `crewmate:<id>` connection with one code, and leave its file as it was (#1073) |
//! | `permissions` | permission modes (#642): the rails, each mode on claude and omp, switching, scopes, comments, the AX, Telegram `/mode`, the contract fixtures |
//! | `policy`      | policy as data (#681): shipped defaults, deny, hold and allow rules, fail closed, owner-only commands |
//! | `profiles`    | project profiles (#686): the template an assigned repository gets, `.atlas/crew.yaml` per task, the toolchain card, the evidence of a changed profile |
//! | `voice`       | dictation (#647): the engines, hints and replacements, the audio's lifetime, Telegram voice notes, the fixtures |
//! | `voice_answers` | spoken replies and voice answers (#648): what needs a tap, exact phrases, choice cards, `spoken`, the fixtures |
//! | `unattended`  | tasks that are not the owner's park on a card on an engine that cannot ask until `allow_unattended_engines` (#687): schedule, delegation, stranger, audit, warning |
//! | `unknown_values` | the fixture of values an old client has never seen (a new state, card, trigger, origin, event): both apps must tolerate it |
//! | `prove_ui`    | a `ui` task needs two agent captures to be done: the card, override/retry, Telegram |
//! | `start_gate`  | the one gate in front of every automatic start (#690): cooldown, hourly cap, a key claimed once per trigger, missed runs, the queue cap, quiet ends, routines migrated |
//! | `notify`      | one notification path with a policy per category (#691): parked cards and failures reach a person, quiet runs nobody, bursts become a count, quiet hours, the push privacy |
//! | `stream_sync` | a reply that streams (`crew_text`, scrubbed, `crew_text_since`) and `crew_sync`: snapshot, unchanged, delta, numbered slim pushes, a told slow client (R12, #709) |
//! | `run_events`  | typed run events, `crew_run_since` and the attention list (N2, #696): tool rows for a headless and a terminal task, the cap, the phone's scopes, oldest first until answered |
//! | `knowledge`   | organization memory (R3, #699): scoped records with provenance, taint pending and quoted as untrusted, the write policy, the prompt block and its caps, owner review, secrets, bounds, the audit, the fixtures |
//! | `devenv`      | a crewmate's own dev environment and the review of its task (#695): the profile decides what the agent starts, ports of its own, services stopped at every end, the gate through the heavy queue, the `review` object |
//! | `devenv_cleanup` | what the next task is told while the one before it is cleaned up, and when it stops waiting (#1543) |
//! | `budget`      | budgets that stop work (#692): tasks per day parks a task on a card, raise and stop, skipped automatic starts, the day's time zone, tokens and cost from recorded engine output, wall time kills the process tree, rebuilt from the files |
//! | `dry_run`     | a dry run (R11, #708): a recorded task decided by the real approval path under a changed policy, a trigger change on a timeline of events, each engine's recorded stream, nothing outside the scratch hub touched |
//! | `unattended_cards` | cards of tasks nobody watches (#1065): `actions: false` drops the instruction and the card, a card of an automation's task expires and the queue moves on, the owner's keep waiting, the limits round-trip |
//! | `memory_archive` | `memory.md` stays bounded (#1066): size on `crewmate_list`, the archive on demand and before a task starts, no text lost, refused while a task runs |
//! | `webhook_delivery` | webhook deliveries: a replayed id enqueues one task (across a restart), the full body in a file (#676) |

mod contract;
pub(crate) mod github_fake;
mod github_filters;
mod github_hook_events;
mod github_in;
mod github_issue_comment;
#[cfg(unix)]
mod github_login;
mod github_out;
mod github_pr_events;
mod github_runs;
#[cfg(unix)]
mod held_turns;
mod payloads;
mod structure;
mod time_contract;

#[cfg(unix)]
mod actions;
#[cfg(unix)]
mod agents_talk;
#[cfg(unix)]
mod agui_end_users;
#[cfg(unix)]
mod agui_inbound;
#[cfg(unix)]
mod agui_outbound;
#[cfg(unix)]
mod agui_real_agents;
#[cfg(unix)]
mod answers;
#[cfg(unix)]
mod approval_input;
#[cfg(unix)]
mod approval_records;
#[cfg(unix)]
pub(crate) mod approvals;
#[cfg(unix)]
mod attachments;
#[cfg(unix)]
mod audit;
#[cfg(unix)]
mod audit_chain;
#[cfg(unix)]
mod audit_fields;
#[cfg(unix)]
mod authors;
#[cfg(unix)]
mod automations;
#[cfg(unix)]
mod budget;
#[cfg(unix)]
mod bypass;
#[cfg(unix)]
mod capabilities;
#[cfg(unix)]
mod capabilities_engines;
#[cfg(unix)]
mod capabilities_secrets;
#[cfg(unix)]
mod capture;
#[cfg(unix)]
mod channels;
#[cfg(unix)]
mod chat_events;
#[cfg(unix)]
mod clean_tree;
#[cfg(unix)]
mod codex_home;
#[cfg(unix)]
mod command_ids;
#[cfg(unix)]
mod concurrency;
#[cfg(unix)]
mod containers_unit;
#[cfg(unix)]
mod crewmate_state;
#[cfg(unix)]
mod crewmate_status;
#[cfg(unix)]
mod crewmates;
#[cfg(unix)]
mod delegation;
#[cfg(unix)]
mod delivery;
#[cfg(unix)]
mod devenv;
#[cfg(unix)]
mod devenv_cleanup;
#[cfg(unix)]
mod digest;
#[cfg(unix)]
mod dry_run;
#[cfg(all(test, unix))]
mod durable_approvals;
#[cfg(all(test, unix))]
mod durable_approvals_gated;
#[cfg(unix)]
mod egress;
#[cfg(unix)]
mod engine_accounts;
#[cfg(unix)]
mod engine_gate;
#[cfg(unix)]
mod engine_gate_real;
#[cfg(unix)]
mod engine_login;
#[cfg(unix)]
mod engine_mcp;
#[cfg(unix)]
mod engine_mcp_secret_real;
#[cfg(unix)]
mod engine_session_continue;
#[cfg(unix)]
mod engine_sessions;
#[cfg(unix)]
mod engine_settings;
#[cfg(unix)]
mod engine_signin_gate;
#[cfg(unix)]
mod engine_start_dir;
#[cfg(unix)]
mod engine_steps;
#[cfg(unix)]
mod engine_stop;
#[cfg(unix)]
mod engine_usage_real;
#[cfg(unix)]
mod engines;
#[cfg(unix)]
mod file_watch;
#[cfg(unix)]
mod first_mate;
#[cfg(unix)]
pub(crate) mod fixture;
#[cfg(unix)]
mod follow_up;
#[cfg(unix)]
mod github_app;
#[cfg(unix)]
mod github_e2e;
#[cfg(unix)]
mod github_webhook;
#[cfg(unix)]
mod group_config;
#[cfg(unix)]
mod group_repos;
#[cfg(unix)]
mod group_status;
#[cfg(unix)]
mod groups;
#[cfg(unix)]
mod guards;
#[cfg(unix)]
mod hook_binding;
#[cfg(unix)]
mod hook_fairness;
#[cfg(unix)]
mod hygiene;
#[cfg(unix)]
mod isolation;
#[cfg(unix)]
mod knowledge;
#[cfg(unix)]
mod limits;
#[cfg(unix)]
mod locate;
#[cfg(unix)]
mod members;
#[cfg(unix)]
mod memory_archive;
#[cfg(unix)]
mod merge_conditions;
#[cfg(unix)]
mod mobile_payloads;
#[cfg(unix)]
mod notify;
#[cfg(unix)]
mod old_crons;
#[cfg(unix)]
mod omp_approval;
#[cfg(unix)]
mod omp_failures;
#[cfg(unix)]
mod omp_mcp;
#[cfg(unix)]
mod org;
#[cfg(unix)]
mod own_computer;
#[cfg(unix)]
mod owner_only;
#[cfg(unix)]
mod pause;
#[cfg(unix)]
mod permission_table;
#[cfg(unix)]
mod permissions;
#[cfg(unix)]
mod policy;
#[cfg(unix)]
mod prepare;
#[cfg(unix)]
mod presence;
#[cfg(unix)]
mod profiles;
#[cfg(unix)]
mod project_members;
#[cfg(unix)]
mod projects;
#[cfg(unix)]
mod prove_ui;
#[cfg(unix)]
mod prs;
#[cfg(unix)]
mod push;
#[cfg(unix)]
mod read_only;
#[cfg(unix)]
mod recruit;
#[cfg(unix)]
mod refusals;
#[cfg(unix)]
mod resource_limits;
#[cfg(unix)]
mod restart;
#[cfg(unix)]
mod run_events;
#[cfg(unix)]
mod run_record;
#[cfg(unix)]
mod secrets;
#[cfg(unix)]
mod side_answer;
#[cfg(unix)]
mod slot_limits;
#[cfg(unix)]
mod start_gate;
#[cfg(unix)]
mod stream_sync;
#[cfg(unix)]
mod summary_health;
#[cfg(unix)]
mod taint_per_task;
#[cfg(unix)]
mod task_hooks;
#[cfg(unix)]
mod tasks;
#[cfg(unix)]
mod team_channel;
#[cfg(unix)]
mod telegram;
#[cfg(unix)]
mod tool_journal;
#[cfg(unix)]
mod toolchain;
#[cfg(unix)]
mod triggers;
#[cfg(unix)]
mod uigate;
#[cfg(unix)]
mod unattended;
#[cfg(unix)]
mod unattended_cards;
#[cfg(unix)]
mod unknown_values;
#[cfg(unix)]
mod untrusted;
#[cfg(unix)]
mod upgrade_isolated;
#[cfg(unix)]
mod upgrade_races;
#[cfg(unix)]
mod voice;
#[cfg(unix)]
mod voice_answers;
#[cfg(unix)]
mod webhook_delivery;
