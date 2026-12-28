/**
 * Owns: the chat's clocks. A row subscribes to the shared clock only while it shows a time that moves, so an idle
 * conversation has no timer at all (amendment 1 §D).
 */
import { clock } from "#lib/clock.svelte.ts";

/** Call during component init; `moving` is read reactively. */
export function tickWhile(moving: () => boolean) {
	$effect(() => (moving() ? clock.every(1000, () => {}) : undefined));
	return clock;
}
