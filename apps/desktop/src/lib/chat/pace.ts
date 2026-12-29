/** Owns: how much of a streaming text is on screen (contract §4: whole words, at most 350 ms behind an arrival). */

export const WINDOW_MS = 350;
/** Between two draws of a message being revealed: each repaints the thread, and 50 ms cost 40 % more processor time. */
export const STEP_MS = 120;

/** The length to show `elapsed` ms after an arrival, when `held` of `text` was already on screen. */
export function revealed(text: string, held: number, elapsed: number): number {
	if (elapsed >= WINDOW_MS) return text.length;
	const at = held + Math.floor(((text.length - held) * elapsed) / WINDOW_MS);
	// Back to the last space, never behind what is already shown.
	let end = at;
	while (end > held && !/\s/.test(text[end]!)) end--;
	return end;
}
