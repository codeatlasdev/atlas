/** Owns: the prompt history of the message box. */

export const HISTORY_MAX = 50;

/** `history` with `msg` first and any earlier copy removed, capped at `HISTORY_MAX`. */
export const pushHistory = (history: string[], msg: string) =>
	[msg, ...history.filter((h) => h !== msg)].slice(0, HISTORY_MAX);
