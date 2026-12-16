/** Owns: the rules of the deck at the foot of the sidebar list: whether it fits, and which crewmates stand on it. */
import type { PresenceKind } from "#lib/crew/status/presence.ts";

/** Most faces on the deck; the rest are a "+N". */
export const DECK_CAP = 8;
/** Height of the deck in px, margins included: the room the list must leave for it. */
export const DECK_HEIGHT = 64;
/** A deck of one face repeats the first mate above it, so it needs at least this many crewmates. */
export const DECK_MIN = 2;

/**
 * Whether the deck is shown: the list leaves `DECK_HEIGHT` free below its last row. `content` is the height of the
 * rows alone (not the scroll height, which the deck itself would change), so showing it never hides it again.
 */
export function deckRoom(viewport: number, content: number, crewmates: number): boolean {
	return crewmates >= DECK_MIN && viewport - content >= DECK_HEIGHT;
}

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
