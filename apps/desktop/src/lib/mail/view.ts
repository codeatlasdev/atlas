/** What a person reads of a message between agents, and how an ask and its reply are read as one. */
import type { TurnData } from "#lib/chat/rows.ts";
import type { Mark, TurnInput } from "#lib/chat/view.ts";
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

/** The messages the thread already holds as words: another agent's, or the person's, that hostd handed over. */
export function heldMail(turns: readonly TurnData[], queued: readonly { id: string }[] = []): Set<string> {
	const held = new Set<string>();
	const of = (client: string) => {
		if (client.startsWith("mail-")) held.add(client.slice(5));
	};
	for (const q of queued) of(q.id);
	for (const { input, turn } of turns) {
		of(input.id);
		if (input.sent?.from?.mail) held.add(input.sent.from.mail);
		for (const i of turn?.items ?? []) {
			if (i.kind !== "said") continue;
			of(i.id);
			if (i.from?.mail) held.add(i.from.mail);
		}
	}
	return held;
}

/**
 * Each message at its time: in the last turn that had started when it was sent, else the first. The flagged copy of a
 * turn is kept per input, so a turn that did not change stays the object the thread's rows were made from.
 */
const made = new WeakMap<TurnInput, { key: string; input: TurnInput }>();

export function withMail<T extends TurnData>(turns: readonly T[], mail: readonly AgentMail[]): T[] {
	const by = new Map<number, Mark[]>();
	for (const x of [...mail].sort((a, b) => a.at - b.at)) {
		let at = 0;
		for (let i = 1; i < turns.length; i++) {
			const started = turns[i]!.turn?.startedAt ?? turns[i]!.input.sent?.at;
			if (started !== undefined && started <= x.at) at = i;
		}
		const marks = by.get(at);
		if (marks) marks.push({ id: x.id, at: x.at });
		else by.set(at, [{ id: x.id, at: x.at }]);
	}
	return turns.map((t, i) => {
		const marks = by.get(i);
		if (!marks) return t;
		const key = marks.map((k) => k.id).join();
		let kept = made.get(t.input);
		if (kept?.key !== key) made.set(t.input, (kept = { key, input: { ...t.input, marks } }));
		return { ...t, input: kept.input };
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

export function stateOf(x: Pick<AgentMail, "state" | "why" | "kind" | "to">): MailView {
	const why = x.why ? whyWords(x.why, x.to) : undefined;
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

/** `name`: who the message is for. */
export function whyWords(code: string, name = ""): string {
	switch (code) {
		case "permission":
			return m.mail_why_permission({ name });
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
		case "slowed":
			return m.mail_why_slowed();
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
