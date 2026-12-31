/** Owns: the queue of messages to be read next, as the place holds it. */
export interface Queued {
	id: string;
	text: string;
	/** On its way, and out of the person's hands: to the app's host, or from there into the running turn. */
	going?: "host" | "turn";
}

export function moved<T>(list: readonly T[], from: number, to: number): T[] {
	const next = list.slice();
	next.splice(to, 0, ...next.splice(from, 1));
	return next;
}
