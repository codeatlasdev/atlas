/** Owns: which crewmates stand on the deck at the foot of the sidebar. */
import type { PresenceKind } from "#lib/crew/status/presence.ts";

/** Most faces on the deck; the rest are a "+N". */
export const DECK_CAP = 7;

/**
 * The faces on the deck: all of them up to `cap`; past it those that need a person or work come first, then the rest
 * in list order, and everything stays in list order on screen (a face that jumps around is noise). `more` is what is left out.
 */
export function deckFaces<T extends { kind: PresenceKind }>(
	mates: readonly T[],
	cap = DECK_CAP,
): { shown: T[]; more: number } {
	if (mates.length <= cap) return { shown: [...mates], more: 0 };
	const rank = (k: PresenceKind) => (k === "needs_you" ? 0 : k === "working" ? 1 : 2);
	const chosen = new Set(
		mates
			.map((x, i) => ({ x, i }))
			.sort((a, b) => rank(a.x.kind) - rank(b.x.kind) || a.i - b.i)
			.slice(0, cap)
			.map((e) => e.i),
	);
	return { shown: mates.filter((_, i) => chosen.has(i)), more: mates.length - cap };
}
