/**
 * What something closed keeps out of sight: the one thing on screen, and the most urgent state inside. A folder, a
 * section and the folded project strip all say it this way (`HeldSign.svelte`, `data-holds` in `side.css`).
 */
import type { AgentState } from "#lib/stores/agents.svelte.ts";

export type Mark = "waiting" | "failed" | "working";

export interface Held {
	current: boolean;
	mark: Mark | null;
}

export interface Inside {
	current?: boolean;
	mark?: Mark | null;
}

/** Who waits for the person comes first, then what failed, then what works. */
const URGENT: readonly Mark[] = ["waiting", "failed", "working"];

export function heldBy(items: readonly Inside[]): Held {
	return {
		current: items.some((i) => i.current),
		mark: URGENT.find((mark) => items.some((i) => i.mark === mark)) ?? null,
	};
}

/** The mark of an agent's state; one at rest has none. */
export const markOf = (state: AgentState | null): Mark | null =>
	state === "waiting" || state === "blocked" ? "waiting" : state === "working" ? "working" : null;
