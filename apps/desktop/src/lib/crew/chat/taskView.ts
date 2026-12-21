/**
 * Owns: pure display helpers for the task thread: time/size formatting, the approval-request
 * summary, date separators and the "who started this task" label. No Svelte, no stores.
 */
import type { TaskSource } from "#lib/crew.ts";
import { dateTime, formatNumber, relative, upperFirst } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";

/** Where a task came from, in words, when it was not typed here: absent for the desktop (and for a delegation, the thread says who). */
export function sourceLabel(source: TaskSource): string | undefined {
	switch (source) {
		case "mobile":
			return m.crew_chat_task_source_mobile();
		case "telegram":
			return m.crew_chat_task_source_telegram();
		case "routine":
			return m.crew_chat_task_source_routine();
		case "trigger":
			return m.crew_chat_task_source_trigger();
		default:
			return undefined;
	}
}

export function fmtTime(tsMs: number): string {
	return dateTime(tsMs, { hour: "2-digit", minute: "2-digit" });
}

export function fmtElapsed(ms: number): string {
	const s = Math.floor(ms / 1000);
	if (s < 60) return `${s}s`;
	const m = Math.floor(s / 60);
	if (m < 60) return `${m}m`;
	const h = Math.floor(m / 60);
	return h < 24 ? `${h}h ${m % 60}m` : `${Math.floor(h / 24)}d ${h % 24}h`;
}

export function fmtTokens(n: number): string {
	if (n >= 1000) return `${formatNumber(n / 1000, { minimumFractionDigits: 1, maximumFractionDigits: 1 })}k`;
	return formatNumber(n);
}

/** "Today", "Yesterday", or "November 13" in the app's language; `today` is injectable for tests. */
export function fmtDate(tsMs: number, today: Date = new Date()): string {
	const d = new Date(tsMs);
	if (d.toDateString() === today.toDateString()) return upperFirst(relative(0, "day"));
	const yesterday = new Date(today);
	yesterday.setDate(today.getDate() - 1);
	if (d.toDateString() === yesterday.toDateString()) return upperFirst(relative(-1, "day"));
	return dateTime(d, { month: "long", day: "numeric" });
}

/** True when a date separator belongs before task `i`: it starts a group and falls on another day than the one before. */
export function needsDateSeparator(tasks: Array<{ ts: number }>, groupStart: boolean, i: number): boolean {
	if (!groupStart || i <= 0) return false;
	return new Date(tasks[i].ts).toDateString() !== new Date(tasks[i - 1].ts).toDateString();
}

/** What hostd says it left out of an event: the size and SHA-256 of a tool input too large to keep in it. */
export interface InputOmitted {
	bytes: number;
	sha256: string;
}

/**
 * `tool_input_omitted` of an event or an audit entry: the field only hostd writes (`agents::put`), `undefined` when it is
 * not there. The one thing that says an input was left out: never the shape of `tool_input`, which an agent writes, so an
 * input that looks like an omission is shown as the input it is.
 */
export function inputOmitted(omitted: unknown): InputOmitted | undefined {
	if (!omitted || typeof omitted !== "object") return undefined;
	const o = omitted as Record<string, unknown>;
	if (typeof o.bytes !== "number" || typeof o.sha256 !== "string") return undefined;
	return { bytes: o.bytes, sha256: o.sha256 };
}

/** The sentence for an input hostd did not keep (an audit line): its size and the start of its digest. */
export function inputOmittedText(omitted: unknown): string | undefined {
	const o = inputOmitted(omitted);
	return o && m.crew_chat_approval_input_too_large({ bytes: o.bytes, digest: o.sha256.slice(0, 12) });
}

// Characters that change what a line looks like without being part of it: C0 and C1 controls, zero-width and bidi marks and
// embeddings and isolates, line and paragraph separators, the BOM. A line break is one too: a value of 300 of them pushes the
// next argument out of the box.
// eslint-disable-next-line no-control-regex
const UNSEEN = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/g;

/**
 * An argument's text as it is shown: every character that is not what it looks like is written as an escape (`\n`, `\t`,
 * `\u202e`), so a value cannot hide the arguments after it nor reorder what is read. `keepLines` leaves line breaks and tabs
 * (the command or the path an input leads with), escaping the rest.
 */
export function escapeUnseen(text: string, keepLines = false): string {
	return text.replace(UNSEEN, (c) => {
		if (c === "\n") return keepLines ? c : "\\n";
		if (c === "\t") return keepLines ? c : "\\t";
		if (c === "\r") return "\\r";
		return `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`;
	});
}

/** Whether a scrollable box has more below what it shows: the cue that says to scroll. */
export const moreBelow = (box: { scrollHeight: number; scrollTop: number; clientHeight: number }): boolean =>
	box.scrollHeight - box.scrollTop - box.clientHeight > 1;

/**
 * Format tool_input for the approval bubble: every argument, so nobody allows what they have not seen. Bash leads with its
 * command and Edit/Write with their file path, as the text they are; every other argument follows as `key: value` lines
 * (an object as JSON), and a tool without a headline is those lines alone. No value can run into the next line or look like
 * something else: its line breaks and invisible or direction-changing characters are written as escapes. The prompt scrolls
 * the result and says when there is more below.
 */
export function formatApprovalInput(toolName: string, toolInput: unknown): string {
	if (!toolInput || typeof toolInput !== "object") return escapeUnseen(String(toolInput ?? ""), true);
	const inp = toolInput as Record<string, unknown>;
	const headKey =
		toolName === "Bash" && typeof inp.command === "string"
			? "command"
			: (toolName === "Write" || toolName === "Edit") && typeof inp.file_path === "string"
				? "file_path"
				: undefined;
	const lines = Object.entries(inp)
		.filter(([k]) => k !== headKey)
		.map(
			([k, v]) =>
				`${escapeUnseen(k)}: ${escapeUnseen(typeof v === "string" ? v : (JSON.stringify(v) ?? String(v)))}`,
		);
	return headKey ? [escapeUnseen(inp[headKey] as string, true), ...lines].join("\n") : lines.join("\n");
}

/** Keys of the per-task "expanded" set: one set holds the folded/full flags of every reply and prompt. */
export const expandKey = {
	full: (id: string) => `${id}:full`,
	/** A long reply, past what fits unfolded (`Foldable`). */
	reply: (id: string) => `${id}:reply`,
	/** A long request of yours. */
	prompt: (id: string) => `${id}:prompt`,
	/** The last message of a task that was stopped. */
	partial: (id: string) => `${id}:partial`,
};

/** Immutable toggle for a `$state<Set>`: returns a new set with `key` added (on) or removed (off). */
export function withKey(set: Set<string>, key: string, on: boolean): Set<string> {
	const next = new Set(set);
	if (on) next.add(key);
	else next.delete(key);
	return next;
}

/**
 * A leading `/ui` marks the message as a UI task (hostd `Task.ui`: it needs two captures the agent took to be
 * done). Same prefix as Telegram's. Returns whether it was there and the prompt without it, empty for a bare
 * `/ui` (which is not a task: the composer says how to use it instead of sending it).
 */
export function splitUi(prompt: string): { ui: boolean; prompt: string } {
	const m = /^\/ui(?:\s+([\s\S]*))?$/.exec(prompt);
	return m ? { ui: true, prompt: (m[1] ?? "").trim() } : { ui: false, prompt };
}

/**
 * A leading `/readonly` marks the message as a task that only looks (hostd `Task.read_only`). Same prefix as Telegram's; it
 * may come before or after `/ui`. A bare `/readonly` is no task: the composer says how to use it.
 */
export function splitReadOnly(prompt: string): { readOnly: boolean; prompt: string } {
	const m = /^\/readonly(?:\s+([\s\S]*))?$/.exec(prompt);
	return m ? { readOnly: true, prompt: (m[1] ?? "").trim() } : { readOnly: false, prompt };
}

/**
 * What the thread shows of a task's card. The server's word is the task's state: a card is live only while the task
 * is `waiting_action`. `answeredHere` is what this view already sent for it (taskId -> value): an older hostd
 * leaves the task `waiting_action` for the whole follow-up turn after an answer, so that card must not stay
 * clickable (a second click was acknowledged and dropped, #524); it goes the moment the task changes state.
 * `pick` is the owner's choice or typed answer to show as their own message, never a secret or a refusal word.
 */
export function cardView(
	t: { id: string; state: string; action?: { kind: string } | null; answer?: string },
	answeredHere: Record<string, string>,
): { live: boolean; pick?: string } {
	const parked = t.state === "waiting_action";
	const local = parked ? answeredHere[t.id] : undefined;
	const speaks = t.action?.kind === "choose" || t.action?.kind === "input";
	const pick = t.answer ?? (speaks ? local : undefined);
	// Shown once the task is past its card, or answered from here while it still reads as parked.
	const answered = !parked || local !== undefined;
	return {
		live: parked && !!t.action && local === undefined,
		pick: answered && pick && t.action?.kind !== "add_trigger" ? pick : undefined,
	};
}
