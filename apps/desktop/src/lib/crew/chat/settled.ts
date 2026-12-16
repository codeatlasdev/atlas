/**
 * What a screen reader is told about the thread: only a reply that SETTLED while this chat was open (done or
 * failed), never the text as it streams in and never the replies already there when the chat opened.
 */
import type { CrewmateTask } from "#lib/crew.ts";

export interface Settled {
	/** Task id -> last state seen; `null` until the first list (the baseline) has been taken. */
	seen: Map<string, string> | null;
	/** Tasks already announced: never again. */
	done: Set<string>;
}

export const newSettled = (): Settled => ({ seen: null, done: new Set() });

const ended = (state: string | undefined) => state === "done" || state === "failed";

/** The most recently settled task among those that just settled in `tasks` (either order), or null. Updates `w`. */
export function nextSettled(w: Settled, tasks: CrewmateTask[]): CrewmateTask | null {
	const before = w.seen;
	w.seen = new Map(tasks.map((t) => [t.id, t.state]));
	if (!before) return null;
	let pick: CrewmateTask | null = null;
	for (const t of tasks) {
		if (!ended(t.state) || w.done.has(t.id) || ended(before.get(t.id))) continue;
		w.done.add(t.id);
		if (!pick || (t.finished_at ?? t.ts) >= (pick.finished_at ?? pick.ts)) pick = t;
	}
	return pick;
}

/** How much of a reply is read out: a screen reader must not recite a page. */
export const ANNOUNCE_CHARS = 280;

/** The reply as one short line: hostd's `spoken` when it has one, else the start of the reply with the markdown marks off. */
export function replyLine(t: CrewmateTask): string {
	const text = (t.spoken?.trim() || t.result || "")
		.replace(/[`*_#>]+/g, "")
		.replace(/\s+/g, " ")
		.trim();
	return text.length > ANNOUNCE_CHARS ? `${text.slice(0, ANNOUNCE_CHARS).trimEnd()}...` : text;
}
