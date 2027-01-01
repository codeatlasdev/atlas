/** Who gets a message of a channel, by the rule hostd applies (`channels.rs`): said under the box before Enter. */

export interface Member {
	item: string;
	name: string;
	handle: string;
	agent: string;
	state: "idle" | "working" | "queued" | "needs_you" | "terminal" | "off" | "ended";
}

/** The tab of a member that is an agent in a terminal (`pane:<tab>:<engine>`). */
export const paneOf = (item: string): string | undefined =>
	item.startsWith("pane:") ? item.slice(5, item.lastIndexOf(":")) : undefined;

const NAMED = /@([\p{L}\p{N}_.-]*)/gu;

export function mentioned(text: string, members: readonly Member[]): Member[] {
	const named = new Set([...text.matchAll(NAMED)].map((x) => x[1]!.replace(/\.+$/, "").toLocaleLowerCase()));
	if (named.has("all")) return [...members];
	return members.filter((m) => named.has(m.handle.toLocaleLowerCase()));
}

/** The named ones, else the ones addressed last, else all. */
export function recipients(text: string, members: readonly Member[], last: readonly string[]): Member[] {
	const named = mentioned(text, members);
	if (named.length) return named;
	const again = members.filter((m) => last.includes(m.item));
	return again.length ? again : [...members];
}
