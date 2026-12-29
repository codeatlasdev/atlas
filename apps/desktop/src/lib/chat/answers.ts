/** Owns: which rows are answers, and which row the thread keeps the start of. */
import type { Row } from "./rows.ts";

const isMessage = (row: Row) => row.kind === "block" && row.block.kind === "message";

/** The keys of the last message of every turn that is over: those get the answer's own row of actions. */
export function answerKeys(rows: readonly Row[]): Set<string> {
	const last = new Map<string, string>();
	const live = new Set<string>();
	for (const row of rows) {
		if (row.kind === "live") live.add(row.turn);
		else if (isMessage(row)) last.set(row.turn, row.key);
	}
	for (const turn of live) last.delete(turn);
	return new Set(last.values());
}

/**
 * The answer written while the reader watched: the last message of the last turn, if that turn was seen running. Before
 * it, a card that asks to trust the folder: what it would run is read before the buttons under it.
 */
export function createKept(): (rows: readonly Row[]) => string | undefined {
	let watched: string | undefined;
	return (rows) => {
		const end = rows.at(-1);
		if (!end) return;
		if (end.kind === "block" && end.block.kind === "trust") return end.key;
		if (end.kind === "live") watched = end.turn;
		if (end.turn !== watched) return;
		for (let i = rows.length - 1; i >= 0 && rows[i]!.turn === watched; i--)
			if (isMessage(rows[i]!)) return rows[i]!.key;
	};
}
