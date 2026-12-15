/** Owns: what the one quiet line under the first mate says about the crew right now (counts only; the words are the catalog's). */
import type { PresenceKind } from "#lib/crew/status/presence.ts";

export type Pulse = {
	/** Crewmates on a task right now (a stale one that went silent is not counted: it is not doing anything). */
	working: number;
	/** Crewmates waiting for a person: the same ones whose face carries the red dot. */
	needsYou: number;
	/** Nobody works and nobody waits: the line says so instead of vanishing, so the column does not jump when work starts. */
	quiet: boolean;
};

/** The pulse of a crew from the presence kind of each of its crewmates. */
export function pulseOf(kinds: readonly PresenceKind[]): Pulse {
	let working = 0;
	let needsYou = 0;
	for (const k of kinds) {
		if (k === "working") working++;
		else if (k === "needs_you") needsYou++;
	}
	return { working, needsYou, quiet: working === 0 && needsYou === 0 };
}
