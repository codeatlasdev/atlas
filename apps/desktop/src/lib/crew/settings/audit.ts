/**
 * The Audit section's logic, kept pure: reading the `crewmate_audit` reply (newest first, as hostd sends it),
 * grouping kinds into the filter, and the one-line summary / copy text of an entry. The entry shape is hostd's
 * (`crates/atlas-host/src/crew/audit`); `audit.test.ts` reads the real reply as a fixture.
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { fromWire, modeLabel } from "#lib/crew/permissionMode.ts";
import { inputOmittedText } from "#lib/crew/chat/taskView.ts";
import { m } from "#lib/i18n/m.ts";

export type AuditKind =
	| "tool_call"
	| "tool_result"
	| "approval_asked"
	| "approval_decision"
	| "approval_mode_changed"
	| "task_queued"
	| "task_started"
	| "task_finished"
	| "config_changed"
	| "secret_set"
	| "secret_read"
	| "secret_denied"
	| "secret_revoked"
	| "secret_restored"
	| "secret_mode_changed"
	| "memory_changed"
	| "profile_changed";

/** Who or what decided or changed something (`crates/atlas-host/src/crew/actor.rs`). */
export interface AuditActor {
	kind: "person" | "policy" | "system" | "timeout" | "agent" | "end_user" | (string & {});
	id: string;
	/** For an end user: how the app names them, and the app (the token's name). */
	name?: string;
	via?: string;
	/** For a person: the channel they used (`desktop`, `phone:<node>`, `telegram:<chat>`). */
	device?: string;
}

/** One line of `audit.jsonl`: the common keys, plus whatever the kind adds (`tool_name`, `decision`, `field`, ...). */
export interface AuditEntry {
	seq: number;
	ts: number;
	kind: string;
	crewmate_id?: string;
	task_id?: string;
	tool_name?: string;
	/** `approval_decision` names the tool in `tool` (the other kinds in `tool_name`). */
	tool?: string;
	tool_input?: unknown;
	/** hostd's word that the input was too large to keep: `{bytes, sha256}`. */
	tool_input_omitted?: unknown;
	decision?: string;
	/** `approval_decision`: `mode`, `grant`, `person`, `rail` or `timeout`. */
	source?: string;
	/** Who switched or answered: `desktop`, `phone:<node>`, `telegram:<chat>`, `owner`; absent when a mode or grant decided. */
	device?: string;
	comment?: string;
	/** The person, rule or crewmate behind the line (newer servers; older ones have `device`). */
	actor?: AuditActor;
	/** The policy rule that decided or held a call. */
	rule?: string;
	/** `approval_asked`: the same call a restart interrupted, asked again. */
	reasked_after_restart?: boolean;
	/** `tool_call` / `tool_result`: SHA-256 of what the tool printed (never the output). */
	result_digest?: string;
	/** `memory_changed`: the size and SHA-256 of `memory.md` after the change. */
	bytes?: number;
	sha?: string;
	/** `profile_changed`: the fields that changed, and who changed them. */
	fields?: string[];
	by?: string | AuditActor;
	field?: string;
	from?: unknown;
	to?: unknown;
	name?: string;
	state?: string;
	prompt?: string;
	[key: string]: unknown;
}

export type AuditGroup = "tools" | "approvals" | "tasks" | "config" | "secrets";

/** Every kind hostd writes for a crewmate and the filter group it sits in; its label is `auditKindLabel`. */
export const AUDIT_KINDS: Array<{ kind: AuditKind; group: AuditGroup }> = [
	{ kind: "tool_call", group: "tools" },
	{ kind: "tool_result", group: "tools" },
	{ kind: "approval_asked", group: "approvals" },
	{ kind: "approval_decision", group: "approvals" },
	{ kind: "approval_mode_changed", group: "approvals" },
	{ kind: "task_queued", group: "tasks" },
	{ kind: "task_started", group: "tasks" },
	{ kind: "task_finished", group: "tasks" },
	{ kind: "config_changed", group: "config" },
	{ kind: "secret_set", group: "config" },
	{ kind: "memory_changed", group: "config" },
	{ kind: "profile_changed", group: "config" },
	{ kind: "secret_read", group: "secrets" },
	{ kind: "secret_denied", group: "secrets" },
	{ kind: "secret_revoked", group: "secrets" },
	{ kind: "secret_restored", group: "secrets" },
	{ kind: "secret_mode_changed", group: "secrets" },
];

export const AUDIT_GROUPS: AuditGroup[] = ["tools", "approvals", "tasks", "config", "secrets"];

export function auditGroupLabel(group: AuditGroup): string {
	switch (group) {
		case "tools":
			return m.crew_settings_audit_group_tools();
		case "approvals":
			return m.crew_settings_audit_group_approvals();
		case "tasks":
			return m.crew_settings_audit_group_tasks();
		case "config":
			return m.crew_settings_audit_group_config();
		case "secrets":
			return m.crew_settings_audit_secrets_group();
	}
}

/** The entries of a `crewmate_audit` reply. A reply without them (an older server) or a malformed row gives none. */
export function parseAudit(reply: unknown): AuditEntry[] {
	const rows = (reply as { entries?: unknown } | undefined)?.entries;
	if (!Array.isArray(rows)) return [];
	const entries = rows.filter(
		(r): r is AuditEntry =>
			!!r &&
			typeof r === "object" &&
			typeof r.seq === "number" &&
			typeof r.ts === "number" &&
			typeof r.kind === "string",
	);
	// `seq` numbers the lines of one log.
	return dedupeBy(entries, (e) => e.seq);
}

export function auditKindLabel(kind: string): string {
	switch (kind) {
		case "tool_call":
			return m.crew_settings_audit_kind_tool_call();
		case "tool_result":
			return m.crew_settings_audit_kind_tool_result();
		case "approval_asked":
			return m.crew_settings_audit_kind_approval_asked();
		case "approval_decision":
			return m.crew_settings_audit_kind_approval_decision();
		case "approval_mode_changed":
			return m.crew_settings_audit_kind_mode_changed();
		case "task_queued":
			return m.crew_settings_audit_kind_task_queued();
		case "task_started":
			return m.crew_settings_audit_kind_task_started();
		case "task_finished":
			return m.crew_settings_audit_kind_task_finished();
		case "config_changed":
			return m.crew_settings_audit_kind_config_changed();
		case "secret_set":
			return m.crew_settings_audit_kind_secret_set();
		case "secret_read":
			return m.crew_settings_audit_secrets_kind_read();
		case "secret_denied":
			return m.crew_settings_audit_secrets_kind_denied();
		case "secret_revoked":
			return m.crew_settings_audit_secrets_kind_revoked();
		case "secret_restored":
			return m.crew_settings_audit_secrets_kind_restored();
		case "secret_mode_changed":
			return m.crew_settings_audit_secrets_kind_mode_changed();
		case "memory_changed":
			return m.crew_settings_audit_kind_memory_changed();
		case "profile_changed":
			return m.crew_settings_audit_kind_profile_changed();
		default:
			return kind;
	}
}

/** Only the entries of one group (`null` = all). */
export function filterAudit(entries: AuditEntry[], group: AuditGroup | null): AuditEntry[] {
	if (!group) return entries;
	const kinds = new Set(AUDIT_KINDS.filter((k) => k.group === group).map((k) => k.kind as string));
	return entries.filter((e) => kinds.has(e.kind));
}

const LIST_MAX = 120;
const clip = (s: string) => (s.length > LIST_MAX ? `${s.slice(0, LIST_MAX)}…` : s);

/** A tool's input as one line: a lone string argument as is (a command, a path), else compact JSON. */
function inputText(input: unknown, omitted: unknown): string {
	// An input hostd left out has none here: only its size and digest (`tool_input_omitted`, written by hostd alone).
	const tooLarge = inputOmittedText(omitted);
	if (tooLarge) return tooLarge;
	if (input == null) return "";
	if (typeof input === "string") return input;
	if (typeof input === "object") {
		const vals = Object.values(input as Record<string, unknown>);
		if (vals.length === 1 && typeof vals[0] === "string") return vals[0];
	}
	return JSON.stringify(input);
}

/**
 * Every state hostd can record for a task (`TaskState` in `crates/atlas-host/src/crew/store/mod.rs`, snake_case).
 * The wire values stay English; `audit.test.ts` reads the Rust enum, so a new variant fails there until it has a message.
 */
export const TASK_STATE_MESSAGES: Record<string, () => string> = {
	queued: () => m.crew_settings_audit_task_state_queued(),
	running: () => m.crew_settings_audit_task_state_running(),
	done: () => m.crew_settings_audit_task_state_done(),
	failed: () => m.crew_settings_audit_task_state_failed(),
	cancelled: () => m.crew_settings_audit_task_state_cancelled(),
	waiting_action: () => m.crew_settings_audit_task_state_waiting_action(),
};

/** A task state as a person reads it; one this build does not know shows as sent. */
export function taskStateLabel(state: string): string {
	return Object.hasOwn(TASK_STATE_MESSAGES, state) ? TASK_STATE_MESSAGES[state]() : state;
}

/** Who answered an approval, readable: `desktop`, `phone:<node>`, `telegram:<chat>`, `none`. */
function answerer(by: string | undefined): string {
	if (!by || by === "none") return m.crew_settings_audit_answer_nobody();
	if (by.startsWith("phone:")) return m.crew_settings_audit_answer_phone({ node: by.slice(6, 14) });
	if (by.startsWith("telegram:")) return m.crew_settings_audit_answer_telegram({ chat: by.slice(9) });
	return m.crew_settings_audit_answer_by({ by });
}

/** A device a person used, readable: `desktop`, `phone:<node>`, `telegram:<chat>`. */
function deviceText(device: string): string {
	if (device.startsWith("phone:")) return m.crew_settings_audit_device_phone({ node: device.slice(6, 14) });
	if (device.startsWith("telegram:")) return m.crew_settings_audit_device_telegram({ chat: device.slice(9) });
	return device;
}

/** Who changed something, readable. `by` is an actor (newer servers) or what older ones wrote. */
function actorText(actor: AuditActor | string | undefined): string {
	if (!actor) return m.crew_settings_audit_actor_owner();
	if (typeof actor === "string")
		return actor === "owner" ? m.crew_settings_audit_actor_owner() : deviceText(actor);
	switch (actor.kind) {
		case "person":
			return actor.device
				? m.crew_settings_audit_actor_person({ device: deviceText(actor.device) })
				: m.crew_settings_audit_actor_owner();
		case "policy":
			return m.crew_settings_audit_actor_policy({ rule: actor.id });
		case "agent":
			return m.crew_settings_audit_actor_agent();
		default:
			return actor.id;
	}
}

/** One line for the list; the full entry is what Copy puts on the clipboard. */
export function auditSummary(e: AuditEntry): string {
	switch (e.kind) {
		case "tool_call": {
			const input = inputText(e.tool_input, e.tool_input_omitted);
			return clip(input ? `${e.tool_name ?? "?"}: ${input}` : `${e.tool_name ?? "?"}`);
		}
		case "tool_result":
			return m.crew_settings_audit_tool_result({
				tool: e.tool_name ?? "?",
				digest: String(e.result_digest ?? "").slice(0, 12),
			});
		case "approval_asked": {
			const input = inputText(e.tool_input, e.tool_input_omitted);
			const tool = e.tool_name ?? "?";
			// The same call a restart interrupted: not a new question.
			if (e.reasked_after_restart) return clip(m.crew_settings_audit_asked_again({ tool, input }));
			return clip(
				input
					? m.crew_settings_audit_asked_to_run_input({ tool, input })
					: m.crew_settings_audit_asked_to_run({ tool }),
			);
		}
		case "approval_decision": {
			const tool = e.tool ?? e.tool_name ?? m.crew_settings_audit_a_tool();
			// `source` says what decided; a person's answer (or an older server's `by`) names the device.
			const answer =
				e.source === "mode"
					? m.crew_settings_audit_answer_mode()
					: e.source === "grant"
						? m.crew_settings_audit_answer_grant()
						: e.source === "rail"
							? m.crew_settings_audit_answer_rail()
							: e.source === "full_bypass"
								? modeLabel("bypass")
								: e.source === "timeout"
									? answerer("none")
									: e.source === "policy" && e.rule
										? m.crew_settings_audit_actor_policy({ rule: e.rule })
										: e.actor?.kind === "person"
											? actorText(e.actor)
											: answerer(e.device ?? (typeof e.by === "string" ? e.by : undefined));
			if (e.source === "timeout") return m.crew_settings_audit_decision_timed_out({ tool, answer });
			switch (e.decision) {
				case "allow":
					return m.crew_settings_audit_decision_allowed({ tool, answer });
				case "deny":
					return m.crew_settings_audit_decision_denied({ tool, answer });
				case "timeout":
					return m.crew_settings_audit_decision_timed_out({ tool, answer });
				default:
					return m.crew_settings_audit_decision_decided({ tool, answer });
			}
		}
		case "approval_mode_changed": {
			const mode = (v: unknown) => {
				const known = fromWire(v);
				return known ? modeLabel(known) : String(v ?? "?");
			};
			return m.crew_settings_audit_mode_changed({
				from: mode(e.from),
				to: mode(e.to),
				answer: answerer(e.device),
			});
		}
		case "task_queued":
			return clip(
				m.crew_settings_audit_task_queued({ source: String(e.source ?? "?"), prompt: e.prompt ?? "" }),
			);
		case "task_started":
			return clip(m.crew_settings_audit_task_started({ prompt: e.prompt ?? "" }));
		case "task_finished": {
			const state = taskStateLabel(e.state ?? "?");
			return e.error
				? m.crew_settings_audit_task_finished_error({ state, error: String(e.error) })
				: m.crew_settings_audit_task_finished({ state });
		}
		case "config_changed":
			return clip(
				m.crew_settings_audit_changed({
					field: e.field ?? "?",
					from: JSON.stringify(e.from),
					to: JSON.stringify(e.to),
				}),
			);
		case "secret_set":
			return m.crew_settings_audit_secret_set({ name: e.name ?? "?" });
		case "secret_read":
			return m.crew_settings_audit_secrets_line_read({
				name: e.name ?? "?",
				task: String(e.task_id ?? "").slice(0, 8) || "-",
				via: String(e.declared_via ?? "?"),
			});
		case "secret_denied":
			return m.crew_settings_audit_secrets_line_denied({
				name: e.name ?? "?",
				task: String(e.task_id ?? "").slice(0, 8) || "-",
				reason: String(e.reason ?? "?"),
			});
		case "secret_revoked":
			return m.crew_settings_audit_secrets_line_revoked({ name: e.name ?? "?" });
		case "secret_restored":
			return m.crew_settings_audit_secrets_line_restored({ name: e.name ?? "?" });
		case "secret_mode_changed":
			return m.crew_settings_audit_secrets_line_mode_changed({
				name: e.name ?? "?",
				from: String(e.from ?? "?"),
				to: String(e.to ?? "?"),
			});
		case "memory_changed":
			return m.crew_settings_audit_memory_changed({ bytes: e.bytes ?? 0, who: actorText(e.actor) });
		case "profile_changed":
			return m.crew_settings_audit_profile_changed({
				fields: (e.fields ?? []).join(", "),
				who: actorText(e.by),
			});
		// What Bypass decided by itself; `full_bypass_decision` is its name in logs up to 1.5.0-alpha.33.
		case "bypass_decision":
		case "full_bypass_decision":
			return modeLabel("bypass");
		default:
			return e.kind;
	}
}

/** What Copy puts on the clipboard: the time, then the whole entry as JSON (nothing is shortened). */
export function auditCopyText(e: AuditEntry): string {
	return `${new Date(e.ts * 1000).toISOString()}\n${JSON.stringify(e, null, 2)}`;
}
