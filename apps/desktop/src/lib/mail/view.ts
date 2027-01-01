/** What a person reads of a message between agents, and how an ask and its reply are read as one. */
import type { TurnData } from "#lib/chat/rows.ts";
import type { TurnInput } from "#lib/chat/view.ts";
import { m } from "#lib/i18n/m.ts";
import type { AgentMail, AgentName, MailState } from "./types.ts";

export interface Pair {
	first: AgentMail;
	/** The answer to an `ask`. */
	reply?: AgentMail;
}

/** Oldest first; a reply goes under its ask. A reply whose ask is not in the list stands on its own. */
export function pairs(mail: readonly AgentMail[]): Pair[] {
	const asked = new Map<string, Pair>();
	const out: Pair[] = [];
	for (const x of [...mail].sort((a, b) => a.at - b.at)) {
		const ask = x.reply_to ? asked.get(x.reply_to) : undefined;
		if (ask && !ask.reply) {
			ask.reply = x;
			continue;
		}
		const pair: Pair = { first: x };
		if (x.kind === "ask") asked.set(x.id, pair);
		out.push(pair);
	}
	return out;
}

/** The messages one conversation (a chat or a terminal) takes part in. */
export const ofTab = (mail: readonly AgentMail[], tab: string) =>
	mail.filter((x) => x.from_tab === tab || x.to_tab === tab);

export interface Placed {
	/** Before the message of this turn. */
	before: Map<string, Pair[]>;
	/** After what the turn answered. */
	after: Map<string, Pair[]>;
}

/** Where each pair stands among the turns of a chat: after the last turn that had started when it was sent. */
export function placePairs(
	turns: readonly { id: string; startedAt: number | undefined }[],
	list: readonly Pair[],
): Placed {
	const out: Placed = { before: new Map(), after: new Map() };
	if (!turns.length) return out;
	for (const pair of list) {
		let last: string | undefined;
		for (const t of turns) if (t.startedAt !== undefined && t.startedAt <= pair.first.at) last = t.id;
		const [map, id] = last === undefined ? [out.before, turns[0]!.id] : [out.after, last];
		const at = map.get(id);
		if (at) at.push(pair);
		else map.set(id, [pair]);
	}
	return out;
}

/**
 * Flags the turns that have messages around them (`TurnInput.before` / `after`). The flagged copy is kept per input,
 * so a turn that did not change stays the object the thread's rows were made from.
 */
const made = new WeakMap<TurnInput, Map<string, TurnInput>>();

export function withMail<T extends TurnData>(turns: readonly T[], placed: Placed): T[] {
	return turns.map((t) => {
		const before = placed.before.has(t.input.id);
		const after = placed.after.has(t.input.id);
		if (!before && !after) return t;
		let by = made.get(t.input);
		if (!by) made.set(t.input, (by = new Map()));
		const key = `${before}${after}`;
		let input = by.get(key);
		if (!input) by.set(key, (input = { ...t.input, before, after }));
		return { ...t, input };
	});
}

export type MailTone = "neutral" | "info" | "success" | "warning" | "error";

export interface MailView {
	tone: MailTone;
	label: string;
	/** Why it waits or was not delivered. */
	why?: string;
	/** 0 sent, 1 handed to the engine, 2 read, 3 answered; -1 it will not arrive. */
	step: -1 | 0 | 1 | 2 | 3;
}

export function stateOf(x: Pick<AgentMail, "state" | "why" | "kind">): MailView {
	const why = x.why ? whyWords(x.why) : undefined;
	const view = { ...STATES[x.state](), why };
	// Neither waiting nor delivered is known.
	if (x.state === "waiting" && x.why === "unknown") view.label = m.mail_state_unknown();
	return view;
}

const STATES: Record<MailState, () => Omit<MailView, "why">> = {
	waiting: () => ({ tone: "warning", label: m.mail_state_waiting(), step: 0 }),
	delivered: () => ({ tone: "info", label: m.mail_state_delivered(), step: 1 }),
	read: () => ({ tone: "info", label: m.mail_state_read(), step: 2 }),
	answered: () => ({
		tone: "success",
		label: m.mail_state_answered(),
		step: 3,
	}),
	refused: () => ({ tone: "error", label: m.mail_state_refused(), step: -1 }),
	expired: () => ({ tone: "neutral", label: m.mail_state_expired(), step: -1 }),
};

export function whyWords(code: string): string {
	switch (code) {
		case "permission":
			return m.mail_why_permission();
		case "more_power":
			return m.mail_why_more_power();
		case "members":
			return m.mail_why_members();
		case "paused":
			return m.mail_why_paused();
		case "silent":
			return m.mail_why_silent();
		case "taken":
			return m.mail_why_taken();
		case "failed":
			return m.mail_why_failed();
		case "cancelled":
			return m.mail_why_cancelled();
		case "engine":
			return m.mail_why_engine();
		case "unknown":
			return m.mail_why_unknown();
		case "draft":
			return m.mail_why_draft();
		case "busy":
			return m.mail_why_busy();
		case "ended":
			return m.mail_why_ended();
		case "limit":
			return m.mail_why_limit();
		case "repeat":
			return m.mail_why_repeat();
		case "quiet":
			return m.mail_why_quiet();
		case "away":
			return m.mail_why_away();
		default:
			return m.mail_why_other({ code });
	}
}

/** `feat-cli/claude@linux` → the worktree, the engine and the computer it is on when not this one. */
export function splitName(name: AgentName): {
	worktree: string;
	agent: string;
	computer?: string;
} {
	const [local = "", computer] = name.split("@");
	const slash = local.lastIndexOf("/");
	return {
		worktree: local.slice(0, Math.max(slash, 0)),
		agent: local.slice(slash + 1),
		computer,
	};
}

/** The engine of a name: `claude-2` is a second `claude`. */
export const engineOf = (name: AgentName) => splitName(name).agent.replace(/-\d+$/, "");

export interface Talk {
	a: AgentName;
	b: AgentName;
	count: number;
	last: number;
}

/** Who spoke with whom, the latest first. */
export function talks(mail: readonly AgentMail[]): Talk[] {
	const by = new Map<string, Talk>();
	for (const x of mail) {
		if (x.from === "person") continue;
		const [a, b] = [x.from, x.to].sort() as [string, string];
		const key = `${a}|${b}`;
		const t = by.get(key);
		if (t) {
			t.count++;
			t.last = Math.max(t.last, x.at);
		} else by.set(key, { a, b, count: 1, last: x.at });
	}
	return [...by.values()].sort((x, y) => y.last - x.last);
}
