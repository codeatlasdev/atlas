/** Owns: the queue of messages to be read next, as the place holds it. */
export interface Queued {
	id: string;
	text: string;
}

export function moved<T>(list: readonly T[], from: number, to: number): T[] {
	const next = list.slice();
	next.splice(to, 0, ...next.splice(from, 1));
	return next;
}
