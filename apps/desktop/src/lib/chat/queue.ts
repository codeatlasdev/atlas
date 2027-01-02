/** Owns: the queue of messages to be read next, as the place holds it. */
import type { From } from "./wire.ts";

export interface Queued {
	id: string;
	text: string;
	/** Another agent's words: sent or removed, never rewritten. */
	from?: From;
	/** On its way, and out of the person's hands: to the app's host, or from there into the running turn. */
	going?: "host" | "turn";
}

export function moved<T>(list: readonly T[], from: number, to: number): T[] {
	const next = list.slice();
	next.splice(to, 0, ...next.splice(from, 1));
	return next;
}

/** One change of the queue, as hostd takes it. */
export type QueueChange =
	| { do: "remove"; client_id: string }
	| { do: "edit"; client_id: string; text: string }
	| { do: "move"; client_id: string; to: number };

/** What turns the queue `held` into `wanted`, in the order to ask for it. */
export function changesOf(held: readonly Queued[], wanted: readonly Queued[]): QueueChange[] {
	// One still on its way to hostd has no place there to change.
	const next = wanted.filter((n) => held.some((q) => q.id === n.id));
	const stays = (q: Queued) => next.some((n) => n.id === q.id);
	const out: QueueChange[] = held.filter((q) => !stays(q)).map((q) => ({ do: "remove", client_id: q.id }));
	const order = held.filter(stays).map((q) => q.id);
	for (const [to, n] of next.entries()) {
		const was = held.find((q) => q.id === n.id);
		if (was && was.text !== n.text) out.push({ do: "edit", client_id: n.id, text: n.text });
		if (order[to] !== n.id) {
			order.splice(order.indexOf(n.id), 1);
			order.splice(to, 0, n.id);
			out.push({ do: "move", client_id: n.id, to });
		}
	}
	return out;
}
