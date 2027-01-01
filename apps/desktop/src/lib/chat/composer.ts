/** Owns: what the message box brings back, and which keys pressed outside it are meant for it. */
import type { TurnData } from "./rows.ts";

export const HISTORY_MAX = 50;

/** `history` with `msg` first and any earlier copy removed, capped at `HISTORY_MAX`. */
export const pushHistory = (history: string[], msg: string) =>
	[msg, ...history.filter((h) => h !== msg)].slice(0, HISTORY_MAX);

/** What the person said in the conversation, newest first; what somebody else said is not theirs to send again. */
export const pastOf = (turns: readonly TurnData[]): string[] =>
	turns.toReversed().flatMap(({ input, turn }) => [
		...(turn?.items ?? [])
			.filter((i) => i.kind === "said" && !i.parent)
			.map((i) => (i as { text: string }).text)
			.toReversed(),
		...(input.sent && !input.sent.author ? [input.sent.text] : []),
	]);

const OWNS_KEYS =
	"a, button, input, textarea, select, summary, [contenteditable], [role=button], [role=option], [role=menuitem], [role=dialog], [role=slider], [tabindex='0']";
/** The focus is on the conversation itself: words typed or pasted there are for the message box. */
export const isLoose = (target: EventTarget | null) =>
	target instanceof Element && !target.closest(OWNS_KEYS);

/** A key that writes. Space scrolls the page, and a shortcut is not text. */
export const writes = (e: KeyboardEvent) =>
	[...e.key].length === 1 &&
	e.key !== " " &&
	!e.metaKey &&
	!e.ctrlKey &&
	!e.altKey &&
	!e.isComposing &&
	!e.defaultPrevented;
