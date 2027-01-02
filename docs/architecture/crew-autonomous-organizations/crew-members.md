# Crew members: people with a role on one server

Design note for [#1254](https://github.com/codeatlasdev/atlas/issues/1254), the data model and the enforcement of people on a crew server, in milestone `1.5.0-alpha.32` ([#1327](https://github.com/codeatlasdev/atlas/issues/1327)). The person-facing slices are their own issues and read what this note defines: invite and join ([#1313](https://github.com/codeatlasdev/atlas/issues/1313)), the People screen ([#1314](https://github.com/codeatlasdev/atlas/issues/1314)), results and cards per person ([#1315](https://github.com/codeatlasdev/atlas/issues/1315)), authors and presence in a shared chat ([#1316](https://github.com/codeatlasdev/atlas/issues/1316)), people outside the team through an app ([#1317](https://github.com/codeatlasdev/atlas/issues/1317)), and a desktop that reaches the server over iroh with no SSH ([#1312](https://github.com/codeatlasdev/atlas/issues/1312)). It refines the "People" part of [crew-access.md](crew-access.md): the wire and the files below replace the `people.*` names there. Same seven fields as every recommendation in this folder.

## Decisions

- **A member is a person other than the owner, reaching the crew through a paired device.** The device record names its member; the member record holds the person. Everything hostd already authorizes (the socket, a paired phone, the one linked Telegram chat) stays the owner's, so a crew with no member is the crew it was.
- **Three roles, in order: `viewer` < `operator` < `owner`.** A role is not a bag of phone scopes. It is the least role each *ability* needs, and every protocol command needs exactly one ability. The table is code (`crates/atlas-host/src/crew/members/roles.rs`, an exhaustive `match` over every command: a new command that nobody placed does not compile), the table below is written from that code by a test, and `member_list` returns it (`roles`, `abilities`) so the join sheet and the People screen word "can" and "cannot" from the same source hostd enforces.
- **One owner.** A crew has one owner: their role cannot change and they cannot be removed. The owner is always a member (`owner`) without a record; naming them or linking their GitHub account stores one.
- **A member never gets the crew user's shell.** Terminals, files, `exec`, updates and the other crew servers are the `computer` ability, the owner's. A member reaches the crew as a paired device with scopes, never over SSH (which is owner-equivalent: it can read the hostd token).
- **hostd decides, every request.** The role is read at the next request, not when the connection opened: a role lowered, a member removed or a device given back apply at once, on the connection that is already open.
- **Operator "within what the owner allows" means these limits**, each an ability only the owner has: `rails` (answer what a rail or one of Atlas's guards holds), `secrets`, `budgets`, `bypass`, `policy`. An operator may always *deny*.
- **Who did it is the member's id, everywhere a person is named.** `actor.id` was always `owner`; it is the member's id when the device is a member's. The audit keeps ids, never names, so a rename or a removal rewrites nothing and what a removed member did stays theirs.
- **The creator of a task is immutable; its owner is not part of this slice.** `Task::creator` is set where the task is made and the task log keeps the stored one over any later copy. Reassigning a task to another member (an assignable owner) is a People feature ([#1314](https://github.com/codeatlasdev/atlas/issues/1314)) and needs no change to what is stored here.
- **`Co-authored-by` follows who steered the task**, with the GitHub account each member linked, through the mechanism a GitHub event already uses (`ATLAS_CO_AUTHOR`).

## Exists

- One person: `actor.id` is `owner` on every channel and `device` is the channel (`crates/atlas-host/src/crew/actor.rs`).
- Paired phones with scopes (`read`, `act`, `approve`, `term_read`, `term_write`): `crates/atlas-host/src/mobile/mod.rs`, `devices.json`. Every phone is the owner's.
- Refusals for a crewmate's own connection (`approval::owner_only`, `crew.approval.forbidden`) and for a phone (`mobile::required_scope`, "not available on mobile").
- A `Co-authored-by` trailer for the person a GitHub event set a task off for: `ATLAS_CO_AUTHOR` and a `commit-msg` hook of the agent's own git (`crew/github/app/hooks.rs`, `docs/crew.md` "Attribution").
- An audit with a hash chain per log that names who decided in `actor` (`docs/architecture/crew-autonomous-organizations/audit-chain.md`).

## Missing

- A way to say "this phone is Ana's, and Ana may answer cards but not change a rule".
- An actor that names a person other than the owner, a task that remembers who made it, and a trailer for each person who steered it.
- A role that applies to commands no scope covers: a phone with `act` could change a crewmate's limits or pause the crew.

## Why

A team that shares one server shares one owner login: every approval, task and rule change is "the owner", and a pull request does not say which person asked for it. Colleagues cannot answer cards without being handed the keys. OpenClaw, Grok Bot, Devin and agentes.chat all have named roles on a shared gateway.

## Data model

| File | What | Notes |
|---|---|---|
| `<hostd dir>/members/members.json` (0600) | `{"members": [Member]}` | Absent on a server that never added one. Never a key of `crew.json` or `devices.json`: an older hostd rewrites those files and drops what it does not know; it never looks here. |
| `<hostd dir>/mobile/devices.json` | `Device.member` (optional) | The one new key. Absent: the owner's device, byte for byte as before. It stays on a revoked device, so the audit can still say whose it was. |
| `tasks.jsonl` | `Task.creator` (an `actor`), `Task.steered_by` (member ids) | Written only for a task a member (or, once members exist, the owner) made through `crewmate_task`. Absent otherwise. |

`Member` is `{id, name, role, github?: {login, id}, created_at, invited_by?}`: `id` is `owner` or `m-` and eight hex digits, `name` is 1 to 64 characters on one line, `role` is `owner`, `operator` or `viewer`, `github` is the account whose noreply address (`<id>+<login>@users.noreply.github.com`) credits them, and `invited_by` is the id of whoever added them. Two members never share a GitHub account.

### People of some projects

A person can be on the server for some of its projects (crew groups), with a role in each: `Member.projects: [{group, role}]`, in **`<hostd dir>/members/project-members.json`** (0600, same shape as `members.json`). `role` is then the highest of them and only bounds what their devices hold.

- **A file of its own, so going back is closed.** An older hostd does not find the person of such a device and refuses it (`crew.member.unknown`). A key in `members.json` would be dropped by it and the person would see the whole server. An invite to a project is hashed another way for the same reason: an older hostd finds its token wrong.
- **Three doors** (`crew/members/reach.rs`). A command: `reach_of` lists what is let through and everything else is refused, so a command added later is closed until somebody places it; the crewmate's group is read on the server and the role is the one in that group. A list: its reply is cut (`Sieve`). A push: `hears` is an exhaustive `match` over the crew's events and lets out only what names a crewmate or a project of theirs.
- **Not theirs is answered as not there**, in the same words for an id of another project and one that never existed.
- **Unknown is closed**: a crewmate in no group, a group or a membership that cannot be read, a line of the file with no project or with the owner's role in one.
- **They are not in `Members::list()`**, the people who are told of everything. Routing offers them the cards of their projects by `role_on`; mentions, follows and Telegram are for people of the whole server.
- **On the wire `projects` replaces `role`**, never both: an older server refuses a request without `role`, where an unknown key would have been ignored and the whole server given.
- When their projects change, their connections are closed and no older `crew_sync` cursor is good, so a client reads everything again.

The members are held in memory (this process is their only writer) and written through one lock with an atomic replace; the copy in memory moves only once the file holds the new list. A `members.json` that cannot be read is never written over: every change is refused naming the file until the owner has looked.

## How a device maps to a member

A paired device belongs to at most one member, named in `Device.member`; none means the owner. The mapping is the only thing that makes a request a member's: a request from `phone:<node>` is decided by the role of the member that node belongs to, and a connection that is not a phone (the socket, Telegram, a crewmate) is the owner's without a lookup.

- `member_assign {id, node_id}` gives a paired, non-revoked device to a member, or back to the owner (`id: "owner"`). It also **sets the device's scopes to the role's ceiling** (viewer: `read`; operator: `read`, `act`, `approve`; owner: all). A role change does the same for the member's devices. So a hostd from before members, which ignores `Device.member`, still stops a member's device at the scopes it knows; a terminal scope never reaches a member's device.
- Pushes are filtered by the same ceiling at run time, whatever the scopes say: a viewer's phone is never pushed a held call (its tool input needs `approve`) or a terminal.
- A device whose member is no longer on record is refused every command with `crew.member.unknown` until the owner assigns it again. It fails closed, never open.
- A device paired again after a revoke is a new device: the pairing code the owner showed is the decision to trust it, and it is the owner's.
- A desktop that reaches the server over iroh ([#1312](https://github.com/codeatlasdev/atlas/issues/1312)) is a device like a phone, with scopes and, when it is a person's, a member. The Mac's own relay to a crew server is one device of the server's (a Mac that relays for several phones is one member's or the owner's, not several).

## The command-to-role table

A command needs one ability; an ability needs a role. The first table is the second one read the other way round, and is what `member_list` returns.

| Ability | What it lets someone do | Least role |
|---|---|---|
| `see` | Look: crewmates, tasks, replies, usage, the audit, the rules as they stand | viewer |
| `task` | Start a task, attach to it, follow it up, cancel it, run an automation once | operator |
| `answer` | Answer a question, a card or a held call | operator |
| `mode` | Switch a crewmate between Ask and Edits | operator |
| `rails` | Answer what a rail or one of Atlas's guards holds | owner |
| `policy` | Change the rules a crewmate works under: policy, tool grants, delegation, what the crew remembers | owner |
| `budgets` | Change a budget or raise it for the day | owner |
| `secrets` | Give, revoke or move a secret | owner |
| `bypass` | Allow Bypass or Full bypass, or put a crewmate in it | owner |
| `settings` | Change the server: limits, Telegram, voice, GitHub, engine sign-in, the AG-UI endpoint, the audit | owner |
| `crew` | Make, edit, pause or delete crewmates, groups, teams, automations and what they know | owner |
| `members` | Add, change and remove members and the devices that are theirs | owner |
| `computer` | Terminals, files, commands, updates, the other crew servers | owner |

Commands, by ability, as `ability_of` places them (this table is written by a test, never by hand: `UPDATE_FIXTURES=1 cargo test -p atlas-host the_design_note`). A command whose arguments move it to a stronger ability is listed under its base: `crewmate_set_approval` with a mode that runs without asking (`bypass`, `full`, `auto`), `crew_settings_set` with `allow_bypass`, `allow_full_bypass` or a `default_approval` that bypasses, `group_defaults_set` and `crewmate_create` or `crewmate_update` with such a mode are `bypass`.

<!-- role-table:start -->
| Ability | Least role | Commands |
|---|---|---|
| `see` | viewer | `agent_history`, `agent_integrations`, `agent_status_all`, `agent_tree`, `agents_overview`, `atlas_update_check`, `capability_list`, `crew_agui_engine_get`, `crew_agui_get`, `crew_attention`, `crew_audit`, `crew_audit_head`, `crew_audit_key`, `crew_audit_verify`, `crew_digest_get`, `crew_digest_list`, `crew_dry_run`, `crew_engine_status`, `crew_github_login_poll`, `crew_github_status`, `crew_plan_usage`, `crew_policy_get`, `crew_presence`, `crew_presence_set`, `crew_prs_ready`, `crew_replays`, `crew_resources_get`, `crew_run_since`, `crew_settings_get`, `crew_sync`, `crew_telegram_status`, `crew_text_since`, `crew_toolchain_status`, `crew_value`, `crew_voice_status`, `crewmate_attachment`, `crewmate_audit`, `crewmate_list`, `crewmate_memory`, `crewmate_resources`, `crewmate_secrets`, `crewmate_tasks`, `crewmate_usage`, `engine_limits`, `git_diff`, `git_status`, `group_instructions`, `group_list`, `group_secrets`, `info`, `knowledge_list`, `member_device_revoke`, `member_leave`, `member_list`, `member_prefs`, `member_prefs_set`, `mobile_invites`, `project_detail`, `project_list`, `project_logs`, `pty_info`, `pty_list`, `push_register`, `push_unregister`, `push_wants`, `running_list`, `worktree_list` |
| `task` | operator | `crew_attention_dismiss`, `crew_send`, `crew_task_unblock`, `crewmate_attachment_put`, `crewmate_cancel`, `crewmate_notify_again`, `crewmate_task`, `crewmate_trigger_run` |
| `answer` | operator | `agent_approval_input`, `agent_approve`, `agent_approve_voice`, `crewmate_action_answer`, `crewmate_action_answer_voice`, `crewmate_answer` |
| `mode` | operator | `crewmate_set_approval` |
| `rails` | owner | none by name: see below |
| `policy` | owner | `capability_server_delete`, `capability_server_set`, `capability_set`, `crew_policy_set`, `crewmate_capability_set`, `crewmate_org_allow_delegation`, `knowledge_policy_set` |
| `budgets` | owner | `crewmate_budget_raise` |
| `secrets` | owner | `crew_secret_mode_set`, `crew_secret_restore`, `crew_secret_revoke`, `crewmate_secret_set`, `group_secret_delete`, `group_secret_set` |
| `bypass` | owner | none by name: see below |
| `settings` | owner | `crew_agui_engine_set`, `crew_agui_set`, `crew_agui_token_create`, `crew_agui_token_revoke`, `crew_audit_accept`, `crew_digest_set`, `crew_engine_account_add`, `crew_engine_account_remove`, `crew_engine_login`, `crew_github_app_convert`, `crew_github_app_manifest`, `crew_github_app_remove`, `crew_github_app_status`, `crew_github_connect_resume`, `crew_github_login_cancel`, `crew_github_login_start`, `crew_github_logout`, `crew_resources_set`, `crew_settings_set`, `crew_telegram_link`, `crew_telegram_set`, `crew_toolchain_record`, `crew_voice_set`, `crewmate_limits_set`, `crewmate_recording_set`, `crewmate_transcribe`, `crewmate_voice_put` |
| `crew` | owner | `crew_pause`, `crew_recruit_turn`, `crew_resume`, `crewmate_archive`, `crewmate_create`, `crewmate_delete`, `crewmate_memory_archive`, `crewmate_memory_set`, `crewmate_org_set`, `crewmate_pause`, `crewmate_pr_watch`, `crewmate_resume`, `crewmate_routine_set`, `crewmate_set_first_mate`, `crewmate_set_group`, `crewmate_triggers_set`, `crewmate_update`, `group_create`, `group_defaults_set`, `group_delete`, `group_instructions_set`, `group_pause`, `group_resume`, `group_update`, `knowledge_add`, `knowledge_decide`, `knowledge_update`, `team_create`, `team_delete`, `team_update` |
| `members` | owner | `invite_create`, `invite_list`, `invite_renew`, `invite_revoke`, `member_add`, `member_assign`, `member_project_set`, `member_remove`, `member_set`, `mobile_activity`, `mobile_devices`, `mobile_invite`, `mobile_invite_dismiss`, `mobile_pair_start`, `mobile_rename`, `mobile_revoke`, `mobile_set_scopes`, `push_forget` |
| `merge` | owner | `crew_prs_merge` |
| `computer` | owner | `agent_bind`, `agent_interrupt`, `agent_launch`, `agent_pane_exited`, `agent_send`, `agents`, `atlas_update`, `channel_create`, `channel_delete`, `channel_get`, `channel_leave`, `channel_list`, `channel_send`, `channel_stop`, `channel_update`, `chat_answer`, `chat_aside`, `chat_aside_stop`, `chat_close`, `chat_commands`, `chat_debug`, `chat_delegate`, `chat_draft`, `chat_file_put`, `chat_list`, `chat_models`, `chat_open`, `chat_options`, `chat_picture`, `chat_picture_put`, `chat_profile`, `chat_queue`, `chat_release`, `chat_send`, `chat_sessions`, `chat_since`, `chat_steer`, `chat_stop`, `chat_suspend`, `chat_switch`, `chat_tell`, `chat_to_crewmate`, `chat_trust`, `clone_cancel`, `clone_plan`, `clone_repos`, `clone_start`, `clone_status`, `computer_add`, `computer_allow`, `computer_confirm`, `computer_list`, `computer_remove`, `computer_rename`, `computer_retry`, `computer_revoke`, `computer_share`, `computer_share_cancel`, `computer_tunnel`, `crew_call`, `crew_host_start`, `crew_servers`, `exec`, `folder_list`, `fs_list`, `fs_mkdir`, `fs_read`, `fs_remove`, `fs_rename`, `fs_stat`, `fs_unwatch`, `fs_watch`, `fs_write`, `git_commit`, `git_commit_message`, `git_pr_create`, `git_push`, `git_stage`, `git_unstage`, `lsp_apply_edit_result`, `lsp_cancel`, `lsp_catalog`, `lsp_change`, `lsp_close`, `lsp_install`, `lsp_log`, `lsp_open`, `lsp_request`, `lsp_restart`, `lsp_save`, `lsp_status`, `lsp_uninstall`, `mail_crew_sees`, `mail_list`, `mail_put`, `mail_quiet`, `mail_read`, `mail_state`, `mail_stop`, `my_work`, `pane_file_put`, `project_action`, `project_folder_create`, `project_folder_delete`, `project_folder_list`, `project_folder_pin`, `project_folder_put`, `project_folder_restore`, `project_folder_update`, `project_service`, `pty_attach`, `pty_attach_raw`, `pty_clear`, `pty_close`, `pty_create`, `pty_detach`, `pty_kill`, `pty_open`, `pty_read`, `pty_resize`, `pty_restore`, `pty_resume`, `pty_resume_with`, `pty_return`, `pty_running`, `pty_signal`, `pty_write`, `shutdown`, `upgrade`, `upgrade_announce`, `worktree_create`, `worktree_remove` |
<!-- role-table:end -->

Two decisions are not in the command's name:

- **A card needs more than `answer` when answering it gives something away** (`card_ability`): a secret is `secrets`, a budget `budgets`, a guard's `override` `rails`, adding an automation or allowing an unattended engine `policy`, connecting GitHub or signing an engine in `settings`. The role is checked before the answer is stored, delivered or its images dropped.
- **A held call that a rail holds needs `rails` to be allowed**; any member with `answer` may deny it, and the audit names them.

A refusal is `crew.member.forbidden` with `args: {role, ability, needs}` and the English sentence "only the owner can <what>: your role on this crew is <role>" (or "to <what> you need the <needs> role"); clients word their own from the code. Owner-only member commands from a phone are refused outright by the scope table (`not available on mobile`) when the phone is the owner's; a member's phone is refused by its role first, so it hears `crew.member.forbidden` naming the role whatever the call (a call the role allows and a phone cannot make keeps `not available on mobile`): changing the people of a crew is done at the computer, except `member_list`, `member_leave` and `member_device_revoke`, which are `read` and narrow (#1314): reading the people, leaving, and giving back a device of one's own. Those three need only `see`; who may revoke which device is decided in the handler, by who asks.

**Removing a member keeps who they were.** The record leaves `members`, and `former` (`{id, name, role, removed_at}`, in `members.json`) keeps their name, because the audit holds ids only and a screen that shows an old task or a card answer still has to say whose it was. `member_list` returns `former`; the audit and the tasks are never rewritten.

## Who did it

- `actor` is the shape in `docs/crew.md` "Who decided": `{kind: "person", id, device}`. For a member's device `id` is the member's id and `device` stays `phone:<node>`. Every place that named the owner by origin now asks the hub (`Actor::of`, `Actor::decision`), which resolves through the device record, revoked or not.
- A task made through `crewmate_task` on a server with members records `creator` (the `actor`) and starts `steered_by` with its id; `task_queued`, `task_started` and `task_finished` carry `actor` (the creator). A follow-up starts with the people who steered the task it follows.
- Answering a question the agent asked (`crewmate_answer`) or a `choose` or `input` card adds the answerer to `steered_by`; a `card_answered` or `ask_answered` line names them. Approving a call is not steering: the decision line (`approval_decision`, `approval_records`) names the person, the commit does not.
- The audit of a server with no member is the audit it was: no `actor` on a task line, no `card_answered` line a tap never wrote. `member_added`, `member_changed`, `member_removed` and `member_assigned` are crew-wide lines naming the owner who did it.
- **The chain is untouched.** Members add lines to existing logs and never rewrite one; the writer, the hash chain and the signed heads are the same code. Removing a member removes a record and revokes devices, and leaves every past line as it was. The test adds, changes and removes members and verifies the chain after each.

## Attribution

`Co-authored-by` extends `ATLAS_CO_AUTHOR`: it holds one `Name <email>` per person, joined by commas (a GitHub login and its noreply address never contain one), and the `commit-msg` hook of the agent's own git adds a trailer for each the message lacks. The people are the person a GitHub event set the task off for (as before) and every member in `steered_by` who linked a GitHub account, in the order they steered it, without duplicates. The environment is built at the start of each turn, so a member who joins the task is credited from the next one.

A member who steered the task and has no GitHub account linked gets no trailer, and the task says so twice: the prompt's commit note tells the agent not to invent one, and the audit has one `co_author_skipped {task_id, members}` line per member and task. A member removed since has no account on record to build a trailer from and is skipped silently.

This works wherever the existing trailer does: when the server has the GitHub App set up and the crewmate has no `GITHUB_TOKEN` of its own (the hook directory and the identity come with the app's environment).

## Migration

- **Existing server, no change:** no file is created, no key is added anywhere, the catalog of commands only grows. `info.caps` has `crew_members`; a client that does not know it ignores it. The test `a_server_with_no_members_is_as_it_was` compares the task, its audit line and the device record with what they were.
- **The first member** creates `members/members.json` and from then on a task made by anyone records its creator (the owner's tasks too, as `owner`).
- **Rollback to an older hostd:** it ignores `members/` and, when it next saves `devices.json`, drops `Device.member`, so a device that was a member's becomes the owner's, held only by the scopes it was given. Assigning a device and changing a role set those scopes to the role's ceiling so that fallback is narrow (a viewer's phone stays read only, nobody's has a terminal), and a new hostd refuses a device whose member is gone. Plan a rollback by removing members first.

## Wire

All additive; the `crew_members` capability advertises them. Owner only (a member gets `crew.member.forbidden`).

| Command | Arguments | Reply |
|---|---|---|
| `member_list` | none | `{active, me, members: [{id, name, role, github?, created_at, invited_by?, last_active?, named?, devices?: [{node_id, name, paired_at, connected, kind?, last_seen?}]}], former: [{id, name, role, removed_at}], roles: [{role, can, cannot}], abilities: [{id, min_role}]}`, the owner first (`named` is only on the owner's entry: true once they gave a name or linked GitHub, else "Owner" is a placeholder each screen words in its own language, as the owner has no record until then); any member (cap `crew_people`, #1314): the owner sees every device, a member only their own (the key is absent for the others) |
| `member_leave` | none | `{removed, devices}`: the caller takes themselves off; the owner cannot (`crew.member.owner_fixed`). Any member (cap `crew_people`) |
| `member_device_revoke` | `node_id` | `{revoked}`: the owner gives back any device, a member only their own (`crew.member.forbidden` for another's). Any member (cap `crew_people`) |
| `member_add` | `name`, `role` (`operator` or `viewer`), `github?: {login, id}` | `{member}` |
| `member_project_set` | `id`, `group` (id or name), `role` (`null` takes the project away), `dry_run?` | `{member}`; the last one: `{removed, devices, removes_member}` (cap `project_members`) |
| `member_set` | `id`, `name?`, `role?`, `github?` (`null` unlinks) | `{member}` |
| `member_remove` | `id` | `{removed, devices}` |
| `member_assign` | `id` (`owner` gives it back), `node_id` | `{member}` |

Codes: `crew.member.forbidden` (`role`, `ability`, `needs`), `crew.member.unknown` (`member`), `crew.member.not_found` (`id`), `crew.member.owner_fixed` (`what`); bad input is `hostd.invalid_argument` with `field` `name`, `role` or `github`. `atlas crew members <server> [list|roles|add|set|remove|assign] [--json]` is the same five commands, through `atlas hostd --crew-call` as the crew user; `--json` prints hostd's reply untouched and the can/cannot words of `roles` come from the reply's own table.

Removing a member revokes their devices at once: a connection of theirs is closed, a push token dropped, the Mac's relay told, and the very next request of a device that was not closed is refused. A save that fails still takes effect in memory and is reported.

## Channels per person (#1315)

[Results and cards per person](https://github.com/codeatlasdev/atlas/issues/1315) is one module, `crates/atlas-host/src/crew/routing.rs`; the user-facing rules are in `docs/crew.md` "Channels per person". The decisions:

- **A chat belongs to one person.** `telegram.json` keeps the token and the owner's chats exactly as before; the chats of members are in `members/telegram.json`. A hostd from before this feature never reads that file, so a member's chat is silent there instead of being read as the owner's (the same reason `members.json` is not a key of `crew.json`). `crew_telegram_link {member}` makes the code; whoever sends `/start <code>` is that member's chat. Existing chats stay the owner's: there is no migration to run.
- **One notifier state per person.** Burst windows, rate limits, push cooldowns and quiet hours are per person (`Notifier::with(who)`), and a member's `channels` and `quiet_hours` are laid over the server's (`Policy::over`). `window_min`, `max_per_window` and `escalation` stay the server's: they protect the server, not a person.
- **Who a report is for is decided in one place** (`routing::route`, the table in its module doc). A server with no member is `[owner]` through the same code, so the notify path is not forked.
- **A decision is an offer.** `routing::offered` remembers who was asked and which Telegram messages carry it; the first answer (`AgentHub::answer` for a call, the card's waiter for a card) removes the offer and edits every other message (`routing::settled`). The loser of a race is told by the coded `crew.card.answered`; `AgentHub::answer` writes who answered in the same critical section that takes the call away, so the loser always finds the winner. The audit gets `card_offered` (once, who was asked), `card_escalated` (each step) and, as before, one decision line naming the winner: a lost race writes nothing.
- **Escalation is sequential, a broadcast is not.** Without `notify.escalation` a card goes to everyone who can answer it at once (the owner among them), so nobody has to wait for anybody. With it, one person at a time: the creator, the order the owner set (people with no channel skipped), the owner last. The messages already sent stay live, so a late answer still wins. A member removed while a card waits for them moves it on at once (`routing::member_removed`), and a question whose only audience was removed goes to the owner.
- **A role binds a chat like a device.** `members::member_of` resolves `telegram:<chat>` as it resolves `phone:<node>`, so the audit names the member, `Actor::of` and `check_origin` work for both, and a viewer's chat answers nothing, creates no task and switches no mode.
- **`ask_user {member}` and `@Name` are routing, not trust.** The agent names who to ask; hostd resolves the name against the members (a name nobody has is refused to the agent with the names there are). Mentions notify, they never grant anything.

## Alternatives

- **Roles as bundles of phone scopes** (the first sketch in [crew-access.md](crew-access.md)). Scopes cover phone commands only; `act` alone lets a phone pause the crew or change a crewmate's limits. Rejected: the role needs its own table over every command. The scopes still serve as a second, coarser limit (the ceiling).
- **A member per SSH user.** SSH is the crew user's shell and the hostd token. Rejected.
- **`people.json` in the crew dir** or `members` in `crew.json`. An older hostd rewrites those files and drops the key. Rejected for the reason `capabilities/` has its own directory.
- **Name in `actor`.** Names change and people are removed; the audit is append-only. Rejected: ids in the audit, names in the record.
- **Checking the role in each handler.** Forty places to forget. Rejected: one gate before dispatch, with the two places that need the card or the call (they know it) deciding the rest.

## Risks

- **A command added later with the wrong ability.** The `match` is exhaustive, so it cannot be forgotten, only misplaced; the note's table is rewritten from it, so a review sees the placement as a diff.
- **A role that cannot be undone on an older hostd** (rollback above). Scopes are the mitigation, and the note says to remove members before rolling back.
- **An operator's `choose` or `input` answer steers a task whose commits they are credited for.** That is the intent; the owner chooses whom to add.
- **Relayed commands.** A Mac that relays for a phone reaches the server as the Mac's own device; whoever holds the Mac's pairing holds that device's role. People should pair with the server themselves.

## Acceptance

Each line is a test (`crates/atlas-host/src/crew/tests/members.rs` unless named):

- A server with no members is as it was; `info.caps` advertises `crew_members` (`a_server_with_no_members_is_as_it_was`).
- Every command is allowed or refused by role, and a refusal names the role (`the_role_table_decides_every_command_and_the_refusal_names_the_role`; the table of this note: `roles.rs`, `the_design_note_lists_every_command_under_the_ability_hostd_enforces`).
- An operator cannot change policy, budgets, secrets or mode to bypass, and cannot allow what a rail holds (the same, and `a_member_may_deny_a_call_a_rail_holds_and_only_the_owner_may_allow_it`).
- A role applies to the next request; a removed member's device stops at once and their token goes (`a_role_changed_applies_to_the_next_request_and_a_removed_member_is_cut_off_at_once`).
- Every audit line of a task or a card answer names the member, the creator does not change, the chain verifies after members are added and removed, and a removed member's past lines keep their id (`the_audit_names_who_made_a_task_and_who_answered_and_the_chain_verifies_after_a_removal`).
- A task steered by two members credits both, and one with no GitHub account is named once (`a_task_steered_by_two_members_credits_both_and_names_the_one_without_an_account`; the real `git` and the hook: `crew/github/app/tests.rs`).
