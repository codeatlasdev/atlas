/**
 * One `command_id` per user action (#682): hostd answers a repeat of a mutating crew command with the first
 * result instead of acting again, so a retry of an action whose reply was lost must carry the SAME id, and a new
 * action a new one. `key` names the action (what it does, to what, with which words): the id of a failed attempt
 * is kept for the next attempt of that key and dropped when one succeeds.
 */
const pending = new Map<string, string>();

/** How many failed actions keep their id; the oldest are forgotten (a person retries what they just did). */
const KEEP = 32;

/** Run `send` with the id of the action `key`: a retry after a failure reuses it, a success retires it. */
export async function withCommandId<T>(key: string, send: (commandId: string) => Promise<T>): Promise<T> {
	let id = pending.get(key);
	if (id === undefined) {
		id = crypto.randomUUID();
		pending.set(key, id);
		if (pending.size > KEEP) pending.delete(pending.keys().next().value as string);
	}
	const out = await send(id);
	pending.delete(key);
	return out;
}
