# Engine wrapper: codex and opencode tool calls through `classify`

Design note for [#713](https://github.com/codeatlasdev/atlas/issues/713) (R16, [recommended-architecture.md](recommended-architecture.md) section 4, "Later layers"). It answers open question [Q8](open-questions.md) and takes the "hostd shell wrapper" that A3 left for later. Same seven fields as every recommendation in this folder. Grounded in `main` at `3c05edc1` (2026-12-09); `[INFERENCE]` marks what was derived and not observed.

## Decisions

1. **codex: a `PreToolUse` command hook, given to each `codex exec` run on its command line.** hostd adds `-c hooks.PreToolUse=[...]`, `-c features.hooks=true`, `-c web_search="disabled"` and `-c features.multi_agent=false` to the argv it already builds (`crew/engine/codex.rs:22-41`; the flag `--dangerously-bypass-hook-trust` is already there). The hook command is `atlas crew gate codex`, a hidden subcommand beside `atlas crew git-credential`, which asks hostd over the crewmate's own hook channel and prints nothing (allow) or exits 2 with the reason (deny).
2. **opencode: a plugin hostd writes beside the omp extension, loaded through the inline config it already sends.** `OPENCODE_CONFIG_CONTENT` (`crew/engine/opencode.rs:24-28`) gains `plugins`, a `permissions` floor of `ask` for everything and a `deny` for `execute` (Code Mode); `--auto` (`opencode.rs:21`) goes away. The plugin decides in `tool.execute.before`. opencode 2 only (the 1.x plugin API is another one); an older opencode fails the turn by name.
3. **Both end in `approval::decide`, the function omp's extension already calls.** The route is `POST /hook/<engine>/decision` (`agents/hook_server.rs:288-304`), which a crewmate token may call for its own pane (`agents/hook_auth.rs:64-77`). So rails, A1 policy, mode, task grants, the person, the `approval_decision` audit, `approvals.jsonl`, `crew_run` `approval_held` events and the delegation lineage apply with no change to `decide` itself.
4. **Not a PATH shim and not codex's app-server approvals** (Alternatives, with the reasons): a shim does not see built-in tools and, under isolation, hostd cannot even set `PATH` for the engine (`crew/spawn/validate.rs:329-336`); app-server approvals do not fire for every call (`approval_policy = "untrusted"` is gone, the CLI refuses it).
5. **hostd's capability becomes "decides every call", not "can ask".** `data/agents.json` gains a `gate` field on codex and opencode (`"pre_tool_use_hook"`, `"plugin"`); `engine::decides(kind)` is `can_ask || gate.is_some()` and replaces `engine::can_ask` at the engine call sites (list under Hostd changes). `can_ask` keeps its meaning for terminal agents, whose launch (`ask_args`, `yolo_for`) is unchanged: a terminal codex or opencode crewmate is **not** wrapped by this item.
6. **The A3 opt-in and W2's hold stop applying to a wrapped engine, and stay for what is not wrapped.** Both read `approval::can_ask` (`runner/unattended.rs:37,46`, `delegation/lineage.rs:138`), which now answers true for a headless codex or opencode crewmate. `allow_unattended_engines` keeps its meaning for the terminal agents that cannot ask, and its text says so.
7. **ask, edits and bypass become real modes for codex and opencode.** `crewmate_create` no longer forces `bypass` (`handlers/crewmates.rs:47-68`), `crewmate_set_approval` stops refusing them (`approval.rs:1286-1290`), `approval_supported` is `true` (`handlers/crewmates.rs:241`). A crewmate already stored in `bypass` stays in it, but `bypass` now means "everything the rails and the policy allow": its calls meet them for the first time. That is the intended change and the CHANGELOG says it.
8. **codex fails open when its hook does not run, so hostd checks that it ran.** Observed: a missing hook command, exit 1, a timeout and a non-JSON reply all let the call proceed; only exit 2 or a deny object blocks. The gate itself exits 2 on every error of its own. The cases it cannot cover (the hook is never started: codex dropped the key, the binary moved) are caught by a readiness signal and a tally, which end the turn and fail the task as `gate_bypassed`. Detection, not prevention: the call that exposes it may already run. opencode is closed by construction (the permission floor), so it needs only a named failure.
9. **State-only tools are allowed without a person.** In `ask`, codex's `update_plan`, `get_goal`, `create_goal`, `update_goal`, `request_user_input`, `list_mcp_resources`, `list_mcp_resource_templates` and opencode's `question` change nothing outside the agent and would otherwise cost one card each. One const in Rust lists them; they are still decided by `decide` (so counted, audited as `source: "inert"` and subject to a `deny` rule) and never held by a mode.
10. **`write_stdin` is a hole the hook cannot close, so a default rule holds what makes it dangerous.** codex runs a command in a long-lived session and `write_stdin` feeds it later without a hook (C9). A shipped default rule `bare_interpreter` holds a shell or an interpreter started with no script or `-c`/`-e` text (`sh`, `bash`, `python3`, `node`, `psql`, ...) for tasks whose origin is not the owner's. For the owner, `bypass` is the choice they made (Q7's reasoning). The coverage table lists it as not covered where the rule can be evaded.
11. **No wire change.** No command, no cap, no push event, no phone scope, no `commands.json` entry: `approval_supported`, `agent_approval`, `agent_approve`, `crew_run` and the audit already carry everything. One internal route is added, `POST /crew/<id>/gate_ready`, in `AGENT_ROUTES` (`agents/hook_auth.rs:16`): HTTP between hostd and the process it started, not the client protocol.
12. **Q8 is answered:** codex and opencode crewmates run automatic work without an opt-in because their calls reach hostd; the opt-in remains only for engines whose calls do not.

## How this was measured

Nothing below is from documentation alone unless it says so. codex-cli 0.172.0 and opencode 2.0.16 (macOS arm64, 2026-12-09) were driven against fake model servers that script the tool calls (a Responses API server for codex, a chat-completions server for opencode), so the exact calls and their order were fixed and no model decided anything. Each hook was a small script writing what it received to a log. The scratch harness is not in the repository; the same experiments become the tests of the implementation (Acceptance).

### codex 0.172.0

| # | Observed |
|---|---|
| C1 | With `-c hooks.PreToolUse=[{matcher="*",hooks=[{type="command",command="<path>"}]}]` and `--dangerously-bypass-hook-trust`, the hook runs before each `exec_command` with stdin `{session_id, turn_id, cwd, hook_event_name, model, permission_mode, tool_name: "Bash", tool_input: {command}, tool_use_id}` and the environment of the codex process (`ATLAS_PANE_KEY` and a custom variable were visible). |
| C2 | Exit 2 with a reason on stderr blocks the call: no `item.started` is emitted and the model reads `Command blocked by PreToolUse hook: <reason>`. |
| C3 | **Fail open.** A missing hook command, exit 1, a hook that outlives its `timeout`, and non-JSON stdout each let the call run. |
| C4 | Without `--dangerously-bypass-hook-trust` a hook given by `-c` does not run (it is "not reviewed"): the flag hostd already passes is required. |
| C5 | `-c features.hooks=true` wins over a trusted repo's `.codex/config.toml` with `features.hooks = false`; without the `-c`, that file turned the hook off. |
| C6 | An `updatedInput` from a second hook rewrote a call after ours allowed it, when the second hook was `.codex/hooks.json` of a project trusted in the crewmate's `$CODEX_HOME/config.toml`, or `$CODEX_HOME/hooks.json` itself (also with `--ignore-user-config`). A project not trusted there was ignored (`Untrusted project-local configuration is disabled`). `-c projects."<dir>".trust_level="untrusted"` did **not** beat a trust written in the config file. |
| C7 | `SessionStart` and `UserPromptSubmit` hooks run in `codex exec`, in that order, before the first model request, so before the first `PreToolUse`. |
| C8 | `apply_patch <<EOF ... EOF` given to `exec_command` reaches the hook as `Bash` with the whole heredoc as `command`; the stream then shows a `file_change` item and no `command_execution`. `view_image` reaches it as `view_image` with `{path}`. An MCP call reaches it as `mcp__<server>__<tool>` with the arguments; so does codex's own `list_mcp_resources` (`list_mcp_resources`, `{}`). |
| C9 | **`write_stdin` is not hooked.** An allowed `exec_command {cmd: "sh", tty: true}` left a session; `write_stdin` typing `echo STDIN-RAN-DENYME > s.txt` ran it, and the hook that denies any call containing `DENYME` never saw it. The docs say the same ("`write_stdin` is transport ... doesn't run `PreToolUse` again"). `-c features.unified_exec=false` changes nothing (the docs: only managed requirements can turn it off). |
| C10 | `-c web_search="disabled"` removes `web_search` from the tools sent to the model; `-c features.multi_agent=false` removes `multi_agent_v1`. |
| C11 | `approval_policy = "untrusted"` is refused (`no longer supported`). `--strict-config` rejects an unknown top-level key of `-c` but not an unknown hook event. |

### opencode 2.0.16

| # | Observed |
|---|---|
| O1 | A plugin directory named in `plugins` of `OPENCODE_CONFIG_CONTENT` loads. `ctx.tool.hook("execute.before", ...)` runs for **every** tool call, including a call to a tool that does not exist, with `{tool, sessionID, agent, messageID, id, input}`; throwing blocks the call and the message reaches the model as the tool's error. |
| O2 | `ctx.permission.hook("evaluate", ...)` runs for each permission check with `{action, resources, effect, source: {id}}` (`source.id` is the same call id as `execute.before`'s `id`); setting `effect = "allow"` turns an `ask` into a run, `"deny"` blocks with the message, and a throw blocks. |
| O3 | With `permissions: [{action:"*", resource:"*", effect:"ask"}]`, no `--auto` and no plugin (or a plugin path that does not exist), `opencode run` prints `! permission requested: shell (...); auto-rejecting` and the call fails with "The user declined this tool call": **fail-closed by construction**. |
| O4 | Child sessions are hooked: a `subagent` call, then the child's `shell` call, each reached `execute.before` (`agent: "general"` for the child). |
| O5 | A repository's `opencode.json` cannot loosen the inline config (an allow-everything `permissions` in the repo left the effect at `ask`), and `plugins: []` in it does not drop ours. A repository plugin (`.opencode/plugins/x`, or in its `opencode.json`) loads **before** ours and can set `effect = "allow"`, but ours runs last and decides. A `plugin.use` policy did **not** stop a repository plugin from loading. |
| O6 | `permissions: [{action:"execute", resource:"*", effect:"deny"}]` removes `execute` (Code Mode) from the tools sent to the model; otherwise an `execute` call is one hooked call whose inner tool calls were not observable. |
| O7 | **Not observed:** an MCP tool through the hook (the toy server I wrote did not load; opencode 2 exposes MCP tools inside Code Mode unless `execute` is denied). The implementation tests use the real `atlas mcp` server. |

## What is covered, exactly

The unit is a **tool call the model makes**. "Covered" means hostd's `decide` runs before the call does and a deny or an unanswered hold stops it.

| Call | codex | opencode |
|---|---|---|
| A shell command | covered: `exec_command` (C1) | covered: `shell` (O1) |
| A file edit or write | covered: an `apply_patch` heredoc is a `Bash` call (C8); the gate reads it as `apply_patch` when the whole command is one such heredoc, so `edits` mode and the tree check work | covered: `write`, `edit` (O1) |
| A file read, glob, grep | `view_image` covered (C8); reads go through the shell, covered as commands | covered (O1) |
| An MCP tool, atlas's own included | covered (C8) | covered by `execute.before` and the permission check [INFERENCE: O7 not observed]; Code Mode denied so none is hidden inside `execute` (O6) |
| Web search or fetch | the hosted `web_search` is **removed** (C10); a fetch is a shell command | covered: `webfetch`, `websearch` (O1) |
| A sub-agent and what it does | `multi_agent_v1` **removed** (C10); delegation goes through hostd (W2) | covered: the child's calls hit the hook (O4) |
| State-only tools (plan, goals, questions) | allowed by the inert list, still decided (Decision 9) | same |
| Text typed into a process an earlier call started | **not covered** (C9): held only for the bare interpreters Decision 10 names | not applicable: no stdin tool [INFERENCE: none in the tool list observed] |
| What an allowed program does (a script the agent wrote, `make`, a git hook) | **not covered**, both engines: it is judged as the command that started it, A1's stated limit; egress (A4) and the one Linux user per crewmate are the second line | same |
| A second hook that rewrites a call after the gate allowed it | **partly**: needs a hook file in a trusted project or in `$CODEX_HOME` (C6); writing one is itself a call hostd holds, because `.codex` is a protected name (`approval.rs` `protected_name`), but a file that already sits in a checkout trusted by hand is not seen | a repository plugin runs code in the agent's process before ours and cannot change our verdict (O5); it is code execution as the crewmate's own user, like any repository script |
| The engine's own work (model requests, token refresh, starting its MCP server) | not a tool call; not covered | same |

What hostd can say with certainty is therefore narrower than "everything codex does": it is every call codex or opencode reports as a tool, minus the three rows above marked not covered. Docs and the crewmate card say so in those words.

## Exists

- One decision point for engines that can ask: `approval::decide` (`crew/approval.rs:780`), in order rails, policy, mode, grants, a person (`approval.rs:1-30`, `classify_under` at `:86`). claude reaches it through `atlas:approve`, omp through a generated extension that fails closed (`crew/engine/omp.rs:335-401`), a terminal agent through its hook.
- The route and its authorization are generic over the agent name: `crew_decision` accepts any `/hook/<agent>/decision` whose body has a crewmate pane key (`agents/hook_server.rs:288-304`), and an isolated crewmate's own token opens it for its own pane only (`agents/hook_auth.rs:64-77`).
- hostd already puts its coordinates in each engine's environment (`TurnCtx::atlas_env`, `crew/engine/launch.rs:160-169`; set after the crewmate's secrets so they cannot replace them, `:172-181`) and already renders one description per engine (`McpServer::codex_overrides`, `:571`; `opencode_config`, `:598`).
- `codex exec --json` and `opencode run --format json` streams are parsed for steps, usage and the tool journal (`engine/codex.rs:154`, `engine/opencode.rs:111`), so the journal and run events keep working untouched.
- `can_ask: false` for both in `crates/atlas-core/data/agents.json:67,83`. What reads it for an engine: `parse_mode` and `approval_supported` (`handlers/crewmates.rs:47-68,241`), `set_approval` (`approval.rs:1286-1290`), the conversational runner's two refusals (`runner/conversation.rs:49-66`), A3's `admit` (`runner/unattended.rs:37-52`), the delegation hold (`delegation/route.rs:178-190`, `lineage.rs:138`) and the mode fragment (`approval.rs:614`).

## Missing

- Anything that gives codex's and opencode's tool calls to `decide`. Today codex runs with whatever the crewmate's own codex config says and opencode with `--auto` (`opencode.rs:21`), so no rule, mode or approval reaches them; A3 only refuses the sources that are not the owner's (`runner/unattended.rs`), and W2 holds a delegation to them.
- A check that the wrapper is there. A hook that does not run is silent for codex.
- A rule for the one call the hook cannot see (`write_stdin`).

## Why

A1's policy and A5's records bind only calls hostd sees. [capability-matrix.md](capability-matrix.md) `HA07` and the A3 text say it: an autonomous codex or opencode crewmate is outside every rule in this folder, so the "never deploy, never push to main, never merge" rules of the target repositories are, for these engines, a prompt. A3 made that visible and opt-in; R16 makes it unnecessary for the engines a wrapper covers, which is what lets the crew use them on schedules, on GitHub events and as delegation targets with the same rails as claude and omp.

## Dependencies

- **#687 (A3)** merged: the opt-in and the card this removes for wrapped engines. **#681 (A1)** (`decide`, rails, rules), **#688 (A5)** (approval records), the tool-call journal, O1's audit and W2's lineage: used as they are.
- Sibling R items (R1, R3 and others) do not touch these files. Shared files get minimal additive edits: `approval.rs` (the tally and the inert list), `agents/hook_auth.rs` (one route), `data/agents.json` (one field), `policy/defaults.rs` (one rule).
- A running codex or opencode on the crew server, minimum versions below. Not a dependency on a root helper change.

## Hostd changes

1. `crates/atlas-core/data/agents.json` and `agents.rs`: optional `gate` on an agent (`"pre_tool_use_hook"` for codex, `"plugin"` for opencode). A test keeps the two files and the doc table in step.
2. `crew/engine/mod.rs`: `decides(kind)`; the call sites above move from `can_ask`/`approval::can_ask` to it for the **engine** path (`approval::can_ask(c)` keeps its terminal branch).
3. `crew/engine/gate.rs` (new): the one description of a gate, `GateSpec`, rendered per engine like `McpServer`: codex `-c` overrides, opencode plugin source plus config. Tool-name normalization lives here (`shell` to `Bash`, a lone `apply_patch` heredoc to `apply_patch` with the patch as `input` so `paths_of` reads it, opencode `patch` to `apply_patch`; everything else as reported).
4. `crew/engine/codex.rs`, `opencode.rs`: add the gate to the argv and the config; drop `--auto`; the opencode plugin file is written into `crewmate_dir` (`crew-runtime/` under isolation, where the agent can read it and not change it) like `omp-approval.ts` (`runner/conversation.rs:127-135`).
5. `atlas-cli`: `atlas crew gate <engine>` (hidden). Reads the hook event from stdin, `Endpoint::from_env` (`crew/github/app/helper.rs`) for the port, token and pane, one POST, prints the engine's wire format. Every failure is an exit 2 with a reason that says what to check. For codex it also answers the `UserPromptSubmit` event by posting `gate_ready` and exiting 0.
6. `agents/hook_auth.rs`, `agents/hook_server.rs`: `gate_ready` as a crewmate route (the list is pinned by a test that names every route).
7. `crew/approval.rs`: the inert list; a per-pane tally (`decided`) bumped on each allow of a wrapped headless engine; `prelude` (`:610`) tells a wrapped engine its mode like claude's. A steer (a mode change, an allow's comment) reaches codex in the same reply, as `additionalContext` of the hook output (documented for `PreToolUse`); opencode's hook can only throw or return, so it hears a steer with the next turn's prelude, like claude.
8. `crew/runner/conversation.rs`: the two refusals at `:49-66` apply to an engine that does not decide; the tripwire cancels the turn through the existing `TurnCancel` and fails the task.
9. `crew/policy/defaults.rs`: `bare_interpreter`, `hold`, origins not the owner's.
10. `docs/crew.md` and `docs/pt-BR/crew.md`: the places that say codex and opencode "cannot ask" (`:186, :332, :418-423, :746, :1090, :1422`), with `source_sha`; a CHANGELOG line under `[Unreleased]`.

## The gate in each engine

### codex

```text
codex exec --json ... \
  -c features.hooks=true -c web_search="disabled" -c features.multi_agent=false \
  -c hooks.UserPromptSubmit=[{hooks=[{type="command",command="<atlas> crew gate codex",timeout=30}]}] \
  -c hooks.PreToolUse=[{matcher="*",hooks=[{type="command",command="<atlas> crew gate codex",timeout=1890}]}]
```

- `<atlas>` is `current_exe()` quoted, as `mcp_command` does; a test binary names its own (`PerRuntime`, like `TEST_MCP_SERVER`).
- The timeout outlives hostd's 30-minute wait (`hook_server.rs:37`) by 90 s, the same chain omp uses: hostd's answer, even a timeout deny with its audit line, comes first (C3: codex's own timeout would **allow**).
- The gate prints, for a deny, nothing on stdout and the reason on stderr with exit 2 (C2); for an allow with a steer, `{"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":"..."}}` and exit 0. It never prints `permissionDecision: "ask"`, which codex ignores.
- Everything it knows comes from codex's own environment (C1) and the argument `codex`; no file is read from the work tree.

**Readiness and tally** (Decision 8). The `UserPromptSubmit` hook posts `gate_ready`; hostd marks the pane. In the stream, a tool item (`item.started` of `command_execution` or `mcp_tool_call`, `item.completed` of `file_change`, the kinds `tool_call` already reads) increments `seen`; each allow the gate gets increments `decided`. When a tool item arrives before `gate_ready`, or `seen > decided`, hostd cancels the turn, audits `gate_bypassed {engine, task_id, why: "not_ready" | "ungated_call", tool}` and fails the task with "codex did not run hostd's hook, so this task was stopped: update codex". Blocked calls emit no item (C2), so denies do not skew the count; a call decided twice by a restart is the same call re-asked and counts once (`approval_records` already matches it).

### opencode

The plugin is a dependency-free module the generated file exports in both shapes the docs allow for a package (`Plugin.define`-compatible `{id, setup}`; no `server()` because a 1.x opencode is refused, below):

- `setup(ctx)` registers `ctx.tool.hook("execute.before", ...)`: POST to `/hook/opencode/decision` with `{pane_key, payload: {tool_name, tool_input}}` (names normalized by the same Rust table, shipped into the plugin as data); on anything but `allow` it throws the reason. It remembers the call ids it allowed.
- It registers `ctx.permission.hook("evaluate", ...)`: for an allowed call id it sets `effect = "allow"` (this is what turns the floor's `ask` into a run); for a permission check whose call id it did not allow it sets `effect = "deny"` with "not decided by hostd" (a path that has a permission check and no `execute.before` cannot run).
- Config: `permissions: [{action:"*",resource:"*",effect:"ask"}, {action:"execute",resource:"*",effect:"deny"}]`, no `--auto`. Without the plugin the floor auto-rejects (O3), so a plugin API change, a plugin that did not load or a gate that crashed ends in refused calls, not run ones. The plugin posts `gate_ready` from `setup`; if the turn ends with calls rejected by the floor and no `gate_ready`, the task fails with "opencode did not load hostd's plugin (opencode 2 or later is required)" instead of a model apologizing for refused calls.
- It runs last (O5), so a repository plugin cannot turn a deny into an allow.

### Common contract

- **Fail closed.** The gate and the plugin allow only on an explicit `allow`; a bad reply, an unreachable hostd, a missing token or a timeout is a block with a reason, as in omp's extension.
- **Same audit, same cards.** A held codex call is an `agent_approval` with `agent: "codex"`; the owner answers it from Desktop, a phone or Telegram like any other; `approval_decision` carries `source`, `rule`, `actor`; the journal and `crew_run` events come from the stream as today.
- **Inert tools** (Decision 9) are allowed by a hostd-side const after the rails, the policy and the `deny` rules, so no mode can hold them.

## Minimum versions

codex: the one that accepts `-c hooks.PreToolUse` and runs `UserPromptSubmit` in `exec` (0.172.0 verified; the floor is whatever the implementation's CI canary and the readiness check establish: an older codex that drops the key is `gate_bypassed: not_ready`, loudly). opencode: 2.0.0 or later, from the plugin docs (V1 plugins do not run in V2; `permission.ask` never fired in 1.x). Both are said in the failure text and in `docs/crew.md`.

## Alternatives

- **A PATH shim.** Judged against bypass and **rejected**: (1) built-in tools never execute a binary: codex's `apply_patch`/`file_change`, MCP calls and `view_image`, opencode's `write`, `edit`, `read`, `webfetch` run inside the engine; (2) `/bin/rm`, `command rm`, `env -i rm`, `python3 -c`, `git` aliases and any interpreter skip a shim by design; (3) codex runs commands as `/bin/zsh -lc '<cmd>'` (the stream shows it), and a login shell re-reads profiles that may reorder `PATH`; (4) under isolation the spawn helper refuses `PATH`, `HOME` and `LD_*` in the environment of an engine (`crew/spawn/validate.rs:329-336`), so hostd cannot even put a shim first; (5) it decides on the program name, with no policy of its own. It would cover a cooperative model's `rm` and nothing else.
- **codex app-server approvals** (`item/commandExecution/requestApproval`, the "protocol integration" of the issue). Rejected: the only policy that asked about every command, `untrusted`, is refused by the CLI (C11), and `on-request` asks only for a sandbox escalation, so an in-sandbox command, a patch or an MCP call never asks; it would also replace `codex exec --json` (steps, usage, session resume, `--output-last-message`) with a new JSON-RPC client. The hook sees each call and keeps the process model.
- **codex execpolicy `.rules`** (`prefix_rule`, `forbidden`/`prompt`): a static prefix list evaluated inside codex. Cannot ask hostd, has no approval, no journal, no run events, and duplicates A1's rules. Not a way to reach `classify`.
- **A codex sandbox or `-s read-only`**: a capability limit, not a decision; complementary to A4's egress, not a substitute.
- **opencode over ACP (`opencode acp`)**, the other protocol the issue names: `session/request_permission` would come to hostd as a client. Rejected for now: it needs hostd to speak ACP (new transport, session and usage handling in place of `run --format json`), and the plugin gives the same decision point with the stream kept. Revisit if the plugin API breaks again (it did between 1.x and 2.0); the floor makes that a loud failure, not a silent one.
- **A canary per codex version** (hostd starts a throwaway codex against a loopback fake model to prove the hook runs, caches the result by binary and mtime): a stronger prevention than the tally. Left out: it needs hostd to impersonate a model API that is changing under it. The tally and readiness need nothing but the stream.
- **`/etc/codex/requirements.toml`** (root; `[features] unified_exec = false`, `allow_managed_hooks_only`, a managed `PreToolUse`): the only way to remove `write_stdin` and to ignore user and project hook files. Optional hardening, documented, not shipped: it is machine-wide, so it would also switch off the hooks `atlas setup codex` gives the crew user's own terminal codex.
- **`--ignore-user-config`**: it ignores `$CODEX_HOME/config.toml`, so the crewmate's provider and model settings are lost, and it did not ignore `$CODEX_HOME/hooks.json` (C6). Not used.

## Risks

- **A behavior change for stored crewmates.** A codex crewmate in `bypass` that ran schedules unattended now meets the rails (a protected path is held) and A1's defaults (destructive hold, protected push deny for automatic origins). That is the point of the item and it is visible: CHANGELOG, `docs/crew.md`, and the first prompt of each turn states the mode. A held call with nobody connected is denied at once, as for claude.
- **codex's hook interface is young.** It moved between 0.158 (what `atlas setup codex` was checked against) and 0.172. The implementation pins it with a test that runs the real codex against a fake model when the binary is installed (skipped with a message when not, like `have_node` in `tests/omp_approval.rs`), and with a fake codex that executes the real generated hook command exactly the way codex does (stdin JSON, exit code semantics). Readiness turns a silent change into a failed task.
- **Detection is after the fact.** `gate_bypassed` ends the turn when the stream shows the call; one call may have run. Prevention for the whole class needs the canary or the root requirements file (Alternatives).
- **The rewrite hole (C6).** Not closed by this item. Mitigated by the rail on `.codex` writes and by projects not being trusted unless someone trusted them in the crewmate's codex home; documented as such.
- **Held calls block a hook for up to 30 minutes.** One short-lived `atlas` process per tool call (the cost is that of starting a Rust binary and one loopback POST; to be measured in the implementation, not assumed), and one that waits per held call. hostd's wait, the gate's read and codex's `timeout` form one chain so the innermost says what happened (`crew/engine/omp.rs:28-31`).
- **`ask` is noisy for codex** (every `ls` is a card). Same as omp; `edits` and per-task grants are the answer, and the inert list removes the pure noise.
- **opencode plugin loading** is a repository-reachable surface (O5: a repository plugin loads). It cannot change the verdict and runs as the crewmate's own user; A4 and isolation are its limits, said in the docs.
- **Rollback.** A rolled-back hostd sends neither `-c hooks` nor the plugin and lets codex run as before; it reads `can_ask: false` and refuses the sources A3 refused. The new `gate` field is ignored by an older `agents.json` reader (serde default); no stored file changes shape.

## Acceptance

From the issue: a codex crewmate's shell command is held by a hold rule, and the A3 opt-in is no longer needed for wrapped engines. Tests first, each red on `main` for the reason given, real hostd and fakes, no fixtures to regenerate (no wire change; the `crewmate_list` fixtures that hold a codex or opencode crewmate change `approval_supported` and are rewritten by the serializer with `UPDATE_FIXTURES=1`).

1. **A hold rule holds a codex shell command** (`tests/engine_gate.rs`). A fake codex that runs the generated hook command for each scripted call, as codex does (C1, C2), a crew policy `hold` rule for `rm`, a codex crewmate in `bypass`, an automatic task. Red on `main`: the task runs the command and no `agent_approval` exists. Green: the call waits as an `agent_approval` with the rule; `agent_approve allow` runs it, `deny` ends it with the comment in the model-visible reason, and `approval_decision` has `rule` and `actor`.
2. **A deny rule ends the call with its reason**, in `bypass`, with the `approval_decision{source: "policy", rule}` line; the same for a `bare_interpreter` start by an automatic task and not by an owner task.
3. **No opt-in:** a schedule on a codex crewmate and on an opencode crewmate runs with no `UnattendedEngine` card and no `unattended_engine` warning in `crewmate_list`; a delegation from an `ask` claude to a codex crewmate is not held for "cannot ask" (`delegation/route.rs:178`) and the child's calls meet the parent's rules. The tests of `tests/unattended.rs` that use codex as the engine that cannot ask now use a terminal codex crewmate (no `engine`), which still cannot.
4. **Modes are real:** `crewmate_create` with `approval: ask` and a codex engine is accepted and defaults to the crew's `default_approval`; `crewmate_set_approval` works; `approval_supported` is `true`; the first prompt of a turn carries the mode fragment.
5. **Fail closed:** the gate exits 2 when hostd is unreachable, when the reply is not JSON, when the token is refused and when the body has no pane; the plugin throws in the same four cases. A fake opencode that loads the **generated** plugin (the pattern of `fake_omp.mjs`) with the plugin removed gets every call auto-rejected.
6. **The tripwire:** a fake codex that skips the hook for one call fails the task as `gate_bypassed: ungated_call`, audits it and cancels the turn; one that never runs `UserPromptSubmit` fails as `not_ready` before its first tool item completes. Blocked calls never trip it.
7. **The real engines** (skipped when absent): codex 0.172.0 against a fake Responses server and opencode 2.0.16 against a fake chat-completions server, re-running the experiments of this note: C1, C2, C3 (a failing hook runs the call, and hostd's tally notices), C8, C9 (the `write_stdin` line runs, and the `bare_interpreter` hold is what stops it for an automatic task), C10; O1 to O6, and O7 with the real atlas MCP server.
8. **Routes:** `AGENT_ROUTES` lists `gate_ready` and a crewmate may call it only as itself (`agents/hook_auth.rs` test); the `agents.json` test pins `gate` on exactly the engines with a wrapper and `can_ask` unchanged.
9. **Docs and UI:** `docs/crew.md` and `docs/pt-BR/crew.md` say what is and is not covered in the words of the table above, `source_sha` updated; the Desktop and Phone mode pickers already follow `approval_supported` and need no change, verified in an invisible desktop instance per `.agents/skills/desktop-debug/SKILL.md` (no strings added to the apps).
