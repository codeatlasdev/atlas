/**
 * Wire types of the Atlas Crew feature: crew servers, crewmates, tasks, triggers and approvals.
 * All crewmate/crew commands go through `hostCall` with an optional `host` arg that routes to
 * the right crew server (e.g. `{ host: "ssh:atlas-crew@server" }`).
 */

import type { Org } from "#lib/crew/org.ts";
import type { Attachment } from "#lib/crew/attachments.ts";
import type { AnsweredBy, Author } from "#lib/crew/chat/authors.ts";

/**
 * The SSH address a crew server was installed with: an address like an ssh_config `Host` (plus the path of the
 * private key file the user picked for it, when they did), never a credential. The crew service user cannot `sudo`,
 * so `atlas crew browsers install|status` need this one.
 */
export interface AdminAddress {
	/** `user@host`. */
	target: string;
	/** Absent for the default port 22. */
	port?: number;
	/** The private key file picked with "Choose another key" (`ssh -i`); absent when ssh finds the key by itself. */
	identity?: string;
}

/** An entry from `~/.atlas/desktop/crew-servers.json`. */
export interface CrewServer {
	/** SSH target, e.g. `atlas-crew@server`. */
	host: string;
	/** Human-readable label. */
	name: string;
	/** The ssh port; absent for 22 and for servers added before the field existed. */
	port?: number;
	/** The admin address it was installed with; absent for servers added before it was kept. */
	admin?: AdminAddress;
	/** `iroh`: joined with a pairing code, as a paired device (`host` is the server's node id); absent: ssh. */
	transport?: "ssh" | "iroh";
}

/** `unknown`: a state a newer crew server sent that this build does not know (`wire.ts` maps it). */
export type CrewmateState = "idle" | "working" | "needs_you" | "unknown";
/**
 * One crewmate's standing (the `status` of a `crewmate_list` entry; separate from `state`, what it is doing, and from
 * the crew-wide `paused` kill switch). `unknown`: a status a newer crew server sent that this build does not know.
 */
export type CrewmateStatus = "active" | "paused" | "archived" | "unknown";
/** What a crewmate's agent may do without asking (hostd `mode`): nothing, file edits in its tree, or every call but the rails. */
export type PermissionMode = "ask" | "edits" | "bypass" | "full";
/** How long an "Allow" lasts: this call (default), or the same kind of call for the rest of that task. */
export type ApprovalScope = "once" | "task";
/** What forced a question even in Bypass: a protected path, or a task started from GitHub or a webhook. */
export type ApprovalRail = "protected_path" | "no_auto";
/** `unknown`: as for `CrewmateState`. */
export type TaskState = "queued" | "running" | "done" | "failed" | "cancelled" | "waiting_action" | "unknown";
export type TaskSource = "mobile" | "desktop" | "telegram" | "routine" | "trigger" | "delegation";

/** A limit of a crew or crewmate budget (`crew_policy_set`, `budget`). */
export type BudgetLimit = "tokens_per_day" | "usd_per_day" | "wall_minutes_per_task" | "tasks_per_day";

/** What a listed crewmate may spend and used today (`crewmate_list`, cap `crew_budget`); absent when nothing limits it. */
export interface CrewmateBudget {
	/** The budget day, `YYYY-MM-DD` on the clock of the crew's budget time zone. */
	day: string;
	/** The limits that bind it: the narrower of the crew's and its own. */
	limits: {
		tokens_per_day?: number;
		usd_per_day?: number;
		wall_minutes_per_task?: number;
		tasks_per_day?: number;
		tz?: string | null;
	};
	used: { tokens: number; usd: number; tasks: number };
	/** What "raise for today" added to today's limits. */
	raised: { tokens: number; usd: number; tasks: number };
	/** The daily limits that are used up. */
	over: BudgetLimit[];
	/** Whether this crewmate records a cost in US dollars (its engine's `reports_usd`): without one, `usd_per_day` never stops it. */
	usd_reported: boolean;
}

// ─── Task actions ─────────────────────────────────────────────────────────────

export type TaskAction =
	| { kind: "connect_github"; reason: string }
	| { kind: "provide_secret"; name: string; label: string; reason: string }
	| { kind: "input"; label: string; reason: string; placeholder?: string }
	| { kind: "choose"; question: string; options: string[] }
	| { kind: "sign_in_engine"; engine: string }
	| { kind: "add_trigger"; trigger: Trigger["kind"]; prompt: string; reason: string }
	| { kind: "refused"; reasons: string[] }
	| { kind: "prove_ui"; reason: string }
	/** A restart cut short calls that act outside the work tree and nothing can check; the owner answers `happened` or `not_happened`. */
	| { kind: "uncertain_call"; reason: string; calls: { call_id: string; tool: string; summary: string }[] }
	/** The task did not start: its engine cannot ask and it is not the owner's (`code` is the stable reason; `reason` English). */
	| { kind: "unattended_engine"; engine: string; origin: string; code: string; reason: string }
	/** An automatic start was dropped because the crewmate's queue was full (#690); answered `dismiss`. */
	| { kind: "dropped"; trigger_id: string; cap: number; dropped: number }
	/** A daily limit of the crewmate is used up (#692); answered `raise` (one more allowance for today) or `stop`. `used` and `max` are in the limit's unit. */
	| {
			kind: "budget";
			limit: BudgetLimit;
			used: number;
			max: number;
			day: string;
			code: string;
			reason: string;
	  }
	/**
	 * Every engine account the crewmate may use is at its plan limit (#1266): the task waits and goes on by itself at `until`
	 * (unix seconds, the earliest return); answered `retry` (try the accounts now) or `stop`. `label` is empty for the default sign-in.
	 */
	| {
			kind: "engine_limit";
			engine: string;
			until: number;
			accounts: { id: string; label?: string; until: number; known: boolean }[];
			code: string;
			reason: string;
	  }
	/** Another crewmate asked this one to do something and the delegation policy holds it (#694); answered `allow` or `deny`. `objective` is what the other agent wrote: show it as data. */
	| {
			kind: "delegation";
			from_crewmate: string;
			from_name: string;
			from_task: string;
			objective: string;
			/** The start of the context the other agent gave (cut at 2000 characters), its whole length, and the paths it named: more agent text, shown as data. */
			context?: string;
			context_chars?: number;
			paths?: string[];
			code: string;
			reason: string;
	  }
	/**
	 * A tool call is held for the owner and nothing runs while it waits (#712): the run ended, the task continues when the call
	 * is answered (with `agent_approve`, as a live one) and ends at `expires_at` (unix seconds) if nobody does. `decision` is set
	 * once it was answered and the task waits in the queue to continue.
	 */
	| {
			kind: "approval";
			req: string;
			tool: string;
			created_at: number;
			suspended_at: number;
			expires_at: number;
			decision?: { allow: boolean };
			code: string;
			reason: string;
	  }
	/** A card kind a newer crew server sent that this build does not know (`wire.ts` maps it). */
	| { kind: "unknown" };

// ─── Triggers ────────────────────────────────────────────────────────────────

export type TriggerKind = "schedule" | "interval" | "webhook" | "github" | "file" | "crewmate" | "service";

/** One rule of a GitHub automation: `value` is a list of alternatives (a single string is read as a list of one). */
export interface GithubFilter {
	field: string;
	op: string;
	value: string[];
}

/** Wire shape: kind is a nested object with a `type` discriminant. */
export interface Trigger {
	id: string;
	/** Nested kind object — e.g. `{ type: "schedule", cron: "0 9 * * 1-5" }` */
	kind:
		| { type: "schedule"; cron: string }
		| { type: "interval"; every_secs: number }
		| { type: "webhook"; token: string }
		| {
				type: "github";
				repo: string;
				events: string[];
				/** Whose events may fire it, by `author_association`. Unset = owner, member, collaborator. */
				authors?: string[];
				allow_auto?: boolean;
				/** The `@handle` of a `mention`; unset = the crewmate's name as a slug. */
				handle?: string;
				/** The GitHub login `issue_assigned` waits for. */
				assignee?: string;
				/** Rules the issue or pull request must all pass before a task is queued (`field` is labels, author, title, draft, head_branch or base_branch). */
				filters?: GithubFilter[];
				/** For `issue_comment`: days after a task ended that a comment on its issue or PR still starts one (server default 7). */
				follow_days?: number;
				/** A watch of this one pull request: removed by the server when it is merged or closed. */
				pr?: number;
		  }
		| { type: "file"; path: string; glob?: string }
		| { type: "crewmate"; from_crewmate: string; on: "done" | "failed" }
		| { type: "service"; project_dir: string; service: string; on: "failed" | "recovered" };
	/** Top-level prompt (supports `{{event}}` substitution). */
	prompt: string;
	enabled: boolean;
	last_fired?: number;
	/** Unix seconds of next scheduled/interval fire; computed by hostd, never sent on input. */
	next_fire?: number;
	/** Why the cron parser refuses this schedule (saved under an older parser); kept as saved, never fires. */
	invalid?: string;
	/** IANA timezone for evaluating cron (e.g. "America/Sao_Paulo"). None = UTC. */
	tz?: string;
	/** The shortest time between two runs this automation starts, in seconds. Absent: no cooldown. */
	cooldown_s?: number | null;
	/** The most runs it starts in any hour. Absent: no cap. */
	max_per_hour?: number | null;
	/** The most runs of this automation waiting in the queue. Absent: 1 for a schedule, interval or after-crewmate automation, none for the event kinds. */
	max_queued?: number | null;
	/** What a schedule or interval does about runs that came due while the server was off. Absent: `run_once`. */
	missed?: MissedPolicy | null;
	/** The agent may end a run with nothing to report and notify nobody. */
	quiet_ok?: boolean;
	/** Every task this automation starts is read-only: hostd refuses each call that writes or reaches outside, in every mode. */
	read_only?: boolean;
	/** `continue`: a task of this automation resumes the conversation of the automation's last task; `fresh`: a new one each time. Absent: as its crewmate. */
	session?: SessionMode | null;
	/** `false`: nobody answers this automation's tasks, so its agent is told not to ask (no card, no question). Absent: it may. */
	actions?: boolean | null;
	/** Minutes a card of its tasks waits before it expires and the task ends; `0`: no limit of its own. Absent: 30. */
	card_timeout_minutes?: number | null;
}

/** `memory` of a listed crewmate and of `crewmate_memory`: the size of `memory.md` against its cap, and of its archive (bytes). */
export interface MemoryInfo {
	bytes: number;
	cap: number;
	over: boolean;
	archive_bytes: number;
}
/**
 * Whether a crewmate's tasks start a conversation of their own (`fresh`), carry on the last one (`continue`) or carry on the
 * latest task about the same GitHub issue, pull request or Telegram chat (`per_subject`, cap `crew_session_subject`).
 */
export type SessionMode = "fresh" | "continue" | "per_subject";
/** `skip`: nothing runs for what was missed; `run_once`: one run, however many were missed; `catch_up`: one each. */
export type MissedPolicy = "skip" | "run_once" | "catch_up";
/** Convenience alias — kind discriminant for UI switch statements. */
export type ScheduleTrigger = Trigger & { kind: { type: "schedule" } };
export type IntervalTrigger = Trigger & { kind: { type: "interval" } };
export type WebhookTrigger = Trigger & { kind: { type: "webhook" } };
export type GithubTrigger = Trigger & { kind: { type: "github" } };
export type FileTrigger = Trigger & { kind: { type: "file" } };
export type CrewmateChainTrigger = Trigger & { kind: { type: "crewmate" } };
export type ServiceTrigger = Trigger & { kind: { type: "service" } };

// ─── Project linking ──────────────────────────────────────────────────────────

export interface CrewmateProject {
	/** Only on a project this client built: hostd lists `{kind, url}` / `{kind, path}`. Read it with `projectName`. */
	name?: string;
	kind: "git" | "path";
	/** Git remote URL (when kind === 'git'). */
	url?: string;
	/** Server-side path (when kind === 'path'). */
	path?: string;
	branch?: string;
}

/** One choice in an ask card. */
export interface AskOption {
	key: string;
	title: string;
	subtitle?: string;
}

/** Interactive ask card attached to a task by the crewmate engine. */
export interface AskCard {
	id: string;
	question: string;
	options: AskOption[];
	/** Whether to show a free-text input. Default true. */
	allow_text?: boolean;
	/** Set by hostd once the user answers. */
	answered?: { kind: "key" | "text"; value: string } | null;
	/** Who answered and from where, on a server with members (`crew::author`, #1316). */
	answered_by?: AnsweredBy;
}

/** Engine configuration for a crewmate. */
export interface CrewmateEngine {
	kind: string;
	provider?: string;
	base_url?: string;
	model?: string;
	/** The reasoning level the owner set (the engine's own word, one of `thinking_levels`); absent: the engine's default. */
	thinking?: string;
	/** omp's model roles (`smol`, `slow`, `plan`). */
	model_roles?: Record<string, string>;
	/** omp compacts the conversation past this many tokens. */
	compaction_threshold_tokens?: number;
	/**
	 * The engine accounts it may run on, in the order it tries them (ids of `crew_engine_status`' `accounts`; `default` is the
	 * sign-in the crew user had). Absent: every account of the engine, the default first. claude and codex only (#1266).
	 */
	accounts?: string[];
}

/** What `crewmate_list` says of a crewmate's engine beyond what the owner set (read-only). */
export interface CrewmateEngineView extends CrewmateEngine {
	/** The words of the engine's reasoning level; absent for an engine with none to set. */
	thinking_levels?: string[];
	/** What it runs at: the setting, else what the engine last reported. */
	effective?: { thinking?: string; model?: string };
	/** What the engine last said it ran the session at (omp), which can differ from the setting: a model clamps a level it does not take. */
	observed?: { thinking?: string; model?: string };
}

export interface PendingApproval {
	req: string;
	tool_name: string;
	/** `null` when the event left the input out because it was too large: `tool_input_omitted` says so, and `agent_approval_input` reads it. */
	tool_input: unknown;
	/** hostd's own word that the input was left out (never the shape of `tool_input`): its size and SHA-256. */
	tool_input_omitted?: { bytes: number; sha256: string };
	pane_key: string;
	/** Set when a rail forced the question (no mode would have allowed it). */
	rail?: ApprovalRail;
	/** What an answer is bound to: the call as it was held (`crew::approval_records`). Sent back with the answer. */
	action_hash?: string;
	/** The policy rule that held the call. */
	rule?: {
		id: string;
		label?: string;
		reason?: string;
		scope?: string;
		/** A merge that waits on evidence: what the rule requires, and once the pull request was read what held and what did not. */
		conditions?: {
			rule: string;
			required: Record<string, unknown>;
			passed?: string[];
			/** `code` and `args` word it in the user's language; `why` is hostd's English sentence, for the audit. */
			failed?: { condition: string; code?: string; args?: Record<string, unknown>; why: string }[];
			pr?: string;
			head?: string;
		}[];
	};
	/** When the wait ends by itself (unix seconds). */
	expires_at?: number;
	/** The run ended at this call and nothing runs while it waits (#712): the task continues when it is answered. */
	suspended?: boolean;
	/** The run may end if this waits long (the crew server has durable approvals for this crewmate). */
	suspendable?: boolean;
	/** The same call a restart interrupted, asked again. */
	reasked_after_restart?: boolean;
}

export interface CrewmateStep {
	ts: number;
	text: string;
	/** The agent's title when the step ran; the chat groups steps under it. */
	group?: string;
}

export interface CrewmateLast {
	text: string;
	state: TaskState;
	/** When the task was created (ms). */
	ts: number;
	/** When it ended (ms); absent while it runs, and on a crew server that predates it. */
	finished_at?: number;
}

export interface Crewmate {
	id: string;
	name: string;
	role: string;
	agent: string;
	/** Legacy two-value form, kept by hostd: `auto` exactly when `mode` is `bypass`. Read `mode`. */
	approval: "ask" | "auto";
	/** What it may use on its own (`limits.json`, cap `crew_limits`); `containers` is its own rootless Docker (cap `crew_containers`). */
	limits?: { memory_max?: number; concurrency?: number; max_queued?: number; containers?: boolean };
	/** How big its memory is against the cap (an older crew server does not say). */
	memory?: MemoryInfo;
	/** The permission mode. Absent on a crew server whose hostd predates permission modes (read it with `modeOf`). */
	mode?: PermissionMode;
	state: CrewmateState;
	/** Absent on a crew server that predates `crewmate_status` (read it with `statusOf`). */
	status?: CrewmateStatus;
	queued: number;
	last?: CrewmateLast;
	running_task?: { id: string; pane?: string };
	pending_approval?: PendingApproval;
	/** The task parked on a card (any kind), when there is one; hostd 1.5.0-alpha.26 and later send it. */
	waiting_task?: { id: string; action: TaskAction; result?: string };
	/** The crew group it is in (#804); absent for the default group and on a crew server without groups. */
	group?: string;
	/** It takes what names no crewmate in its group (#1259): present on one crewmate per group, and one of the crewmates in no group. */
	first_mate?: boolean;
	/** Its team, manager and charter (#698); absent while it has none, and on a crew server that predates them. */
	org?: Org;
	/** Unvalidated wire value; render through `normalizeLook`. */
	look?: unknown;
	/** Engine config (set by the onboarding conversation), with what it runs at. */
	engine?: CrewmateEngineView;
	/** Linked project (set during onboarding or later in profile). */
	project?: CrewmateProject;
	/** Triggers configured for this crewmate. */
	triggers?: Trigger[];
	/**
	 * Whether this crewmate's engine supports approval prompts.
	 * Present only when `engine` is set. False for codex and opencode, whose `mode` is always `bypass`.
	 * When false: the UI shows the mode fixed, with the reason, and no way to change it.
	 */
	approval_supported?: boolean;
	/** Tasks that are not the owner's run on this engine, which cannot ask, because the crew policy allows it (warn). Absent otherwise. */
	unattended_engine?: boolean;
	/** the engine does not run in a configuration directory hostd owns on this server (the root helper is older than hostd): tasks that are not the owner's wait for the opt-in. Absent otherwise. */
	engine_unsealed?: boolean;
	/** The server's omp cannot be told to load only the Atlas MCP server (older than 19.4.3), so a user-level `atlas mcp` may add the project tools unscoped. Absent until its omp was asked. */
	engine_mcp_not_exclusive?: boolean;
	/** Its hook calls are tied to a task only by a token that ends with the task, because it does not run as its own Linux user (isolation): a task can read a sibling's. Absent when isolated (#1091). */
	hook_task_unbound?: boolean;
	/** A daily limit of its budget is used up: new tasks wait on a card. Absent otherwise (#692). */
	over_budget?: boolean;
	/** Its budget and what it used today; absent while nothing limits it (#692). */
	budget?: CrewmateBudget;
	/**
	 * Current setup conversation step. Present while the crewmate hasn't finished its
	 * initial setup chat; cleared (absent) once setup completes.
	 */
	setup_step?: string;
	/** Per-crewmate short replies toggle. Absent = use crew default (on). */
	short_replies?: boolean;
	/** The agent ends each reply with a `spoken:` line for listening (the chat's "Read replies aloud" turned it on). */
	spoken_replies?: boolean;
	/** Whether its tasks start a conversation of their own or carry on the last one; `fresh` when the server does not say. */
	session?: SessionMode;
}

/** Where a task from GitHub came from and where its reply goes (hostd's `GithubOrigin`). */
export interface GithubOrigin {
	repo: string;
	kind:
		| "mention"
		| "issue_assigned"
		| "ci_failed"
		| "pr_review_comment"
		| "pr_opened"
		| "pr_review_requested"
		| "issue_opened"
		| "ci_passed"
		| "pr_synchronize"
		| "issue_comment"
		| "workflow_run"
		| "deployment_status";
	number?: number;
	comment_id?: number;
	branch?: string;
	/** The branch a PR merges into (the PR kinds). */
	base?: string;
	reply_comment_id?: number;
}

/** What a task waits on right now (`kind: "child"`: a task it delegated, `ref` is that task's id). */
export interface TaskWaitingOn {
	kind: "approval" | "input" | "child" | "budget" | "account";
	ref: string;
}

/** `Task.run`, every field optional. A delegated task (`source: "delegation"`) names its parent and how deep it is. */
export interface TaskRun {
	parent?: { crewmate: string; task: string };
	depth?: number;
	taint?: { source: string; reason: string };
	waiting_on?: TaskWaitingOn;
	budget?: { tokens?: number; wall_minutes?: number; usd?: number };
	/** The engine account that carries the task now; only on a server with several accounts for the engine (#1266). `label` is empty for the default sign-in. */
	account?: { id: string; label?: string };
}

/** One file of a finished task's review: the lines it added and removed since the base the work is measured against. */
export interface ReviewFile {
	path: string;
	additions: number;
	deletions: number;
}

/** What a person looks at before trusting a finished task (hostd's `Review`, built when the task ends). */
export interface TaskReview {
	branch?: string;
	/** The pull request the task opened. */
	pr_url?: string;
	/** Most changed first, at most 100; `files_total` counts them all. */
	files?: ReviewFile[];
	files_total: number;
	additions: number;
	deletions: number;
	/** The repository's gate as the server ran it through its heavy queue; `ran: false` when the profile has one and the agent never ran it; absent when the profile has none. `running`: the task ended while the run went on, the server updates it when it ends. `error`: why a run has no verdict of its own (it ran out of memory, it was cancelled). */
	gate?: {
		ran: boolean;
		command: string;
		exit_code?: number | null;
		ran_at?: number;
		heavy?: boolean;
		running?: boolean;
		error?: string;
	};
	captures?: { name: string; path: string; mime: string }[];
	/** The task changed `.atlas/crew.yaml`: the fields whose lines changed. */
	profile?: { status: "added" | "changed" | "deleted"; fields: string[] };
}

/** What happened to the message about a task, for one person on one channel (`crew::delivery`). Times are unix seconds. */
export interface TaskDelivery {
	who: string;
	channel: string;
	state: string;
	at: number;
	reason?: string;
	status?: number;
	until?: number;
	count?: number;
}

/** Why a task did not finish and where it stopped (`crew::ended`): `class` is a code, `detail` what it names. */
export interface TaskEnded {
	class: string;
	detail?: string;
	rule?: string;
	stopped_at?: string;
	item?: number;
	of?: number;
}

/** What a tool that keeps being refused needs from the owner (`crew::refusals`). */
export interface TaskNeed {
	kind: string;
	what: string;
	tool: string;
	label?: string;
	times: number;
	at: number;
}

export interface CrewmateTask {
	id: string;
	deliveries?: TaskDelivery[];
	/** How a `done` task ended when that is more than done: `quiet`, an automation that had nothing to report. */
	outcome?: string;
	ended_because?: TaskEnded;
	needs?: TaskNeed[];
	ts: number;
	source: TaskSource;
	prompt: string;
	state: TaskState;
	pane?: string;
	/** Crewmate's markdown reply (replaces plain `result` for engine crewmates). */
	reply?: string;
	result?: string;
	error?: string;
	/** The stable name of `error` when hostd ended the task itself (`crew.budget.wall_time`, `crew.budget.stopped`): word it with `taskError`. */
	error_code?: string;
	/** The task's run record (`store::run`): where it descends from, what it waits on, what it may spend. */
	run?: TaskRun;
	started_at?: number;
	finished_at?: number;
	steps?: CrewmateStep[];
	/** Interactive ask card; present while crewmate waits for user input. */
	ask?: AskCard;
	/** ID of the trigger that fired this task (links to crewmate.triggers[i].id). */
	trigger_id?: string;
	/** Resolved trigger event line for the chat thread (UI-computed). */
	trigger_event?: { kind: TriggerKind; summary: string };
	/** Per-turn usage data from the engine. */
	usage?: {
		model?: string;
		input_tokens?: number;
		output_tokens?: number;
		cache_read?: number;
		cache_write?: number;
		cost_usd?: number;
		duration_ms?: number;
	};
	/** Crew action blocking task progress; present when state is "waiting_action". */
	action?: TaskAction;
	/** What to read aloud for this finished task (hostd's, at most 300 characters); empty or absent: nothing to say. */
	spoken?: string;
	/** Original full reply before summarization; present only when summarized is true. */
	reply_full?: string;
	/** True when result is a summary and reply_full holds the original. */
	summarized?: boolean;
	/** What the user picked/typed for the task's choose/input action; `action` keeps the question. */
	answer?: string;
	/** Who picked or typed `answer`, and from where, on a server with members (`crew::author`, #1316). */
	answer_by?: AnsweredBy;
	/** Who wrote the prompt, on a server with members (`crew::author`, #1316). Absent on a server with none. */
	author?: Author;
	/** The end user a `choose` or `input` card is a question to (#1394): only they answer it; members read it, with no controls. */
	for_end_user?: Author;
	/** What the agent says it is working on (omp's session title), shown on the live card while it runs. */
	title?: string;
	/** IANA timezone sent with the task; hostd uses it for cron evaluation and agent context. */
	tz?: string;
	/** True once a server restart interrupted the task and it was started again (the chat says so). */
	resumed?: boolean;
	/** How many restarts interrupted it; the server fails the task after too many. */
	restarts?: number;
	/** Set while the task waits for the crewmate's project to download ("codeatlasdev/ui"); gone once it can start. */
	preparing?: string;
	/** Why a queued task is not starting yet ("server busy": every agent slot of the crew server is taken); gone once it starts. */
	waiting_for?: string;
	/** The GitHub issue, PR or comment this task answers; hostd posts and edits its progress comment there. */
	origin?: GithubOrigin;
	/** Images sent with the prompt; the bytes are fetched with `crewmate_attachment` (`lib/crew/attachments.ts`). */
	attachments?: Attachment[];
	/** The task changes what people see: it is only done with two captures the agent took (`prove_ui` otherwise). */
	ui?: boolean;
	/** The task only looks: hostd refuses every call that writes or reaches outside, whatever the mode (an older server never sets it). */
	read_only?: boolean;
	/** How many calls hostd refused this read-only task; some means the "Run again with changes allowed" card. */
	read_only_refused?: number;
	/** The finished task of this crewmate this one follows up: it started from that task's work and was told its request and reply. */
	follow_up_of?: string;
	/** Branch, pull request, files, gate and captures of a task that ended; absent when it left nothing to review. */
	review?: TaskReview;
}

export interface CrewSettingsData {
	short_replies: boolean;
	short_replies_model?: string;
}

/** One per-turn row from the CrewmateUsage response. */
export interface CrewmateUsageRecord {
	crewmate_id: string;
	engine: string;
	ts: number;
	model?: string;
	input_tokens?: number;
	output_tokens?: number;
	cache_read?: number;
	cache_write?: number;
	cost_usd?: number;
	duration_ms?: number;
}

export interface Routine {
	id: string;
	cron: string;
	prompt: string;
	enabled: boolean;
	last_run?: number;
}

/** Identifies a selected crewmate by its hostd routing key and crewmate id. */
export interface CrewmateSelection {
	/** `""` for local, `"ssh:atlas-crew@server"` for remote. */
	hostKey: string;
	/** Display name of the host. */
	hostName: string;
	crewmateId: string;
}

/** Key name of a secret stored for a crewmate (value never returned by any command). */
export interface CrewmateSecretKey {
	key: string;
}
