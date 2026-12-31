/** The order and the words of a project's conversations and terminals. */
import type { AgentState } from "#lib/stores/agents.svelte.ts";

export interface Ordered {
	tab: { id: string };
	state: AgentState | null;
	/** When it was last used. */
	since: number;
}

const rank = (s: AgentState | null) => (s === "blocked" || s === "waiting" ? 0 : s === "working" ? 1 : 2);

/**
 * What waits for the person, what works, then the rest by last use. `frozen` is the order on screen while the pointer is
 * over the list: nothing moves under it, and what is new goes last.
 */
export function orderWork<R extends Ordered>(rows: readonly R[], frozen: readonly string[] | null): R[] {
	const sorted = rows.toSorted((a, b) => rank(a.state) - rank(b.state) || b.since - a.since);
	if (!frozen) return sorted;
	const at = (r: R) => {
		const i = frozen.indexOf(r.tab.id);
		return i < 0 ? frozen.length : i;
	};
	return sorted.sort((a, b) => at(a) - at(b));
}

/** Names that more than one row carries. */
export function twinNames(rows: readonly { name: string }[]): Set<string> {
	const seen = new Set<string>();
	const twins = new Set<string>();
	for (const { name } of rows) (seen.has(name) ? twins : seen).add(name);
	return twins;
}

export const shortBranch = (branch: string): string => branch.slice(branch.lastIndexOf("/") + 1);
