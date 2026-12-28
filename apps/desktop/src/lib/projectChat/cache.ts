/**
 * Owns: the app's own copy of the last conversation, shown read-only while hostd is away: its newest lines.
 */
import type { Store } from "./outbox.ts";
import type { Raw } from "./thread.ts";

const CACHE = "atlas.chat.last";
const CACHE_MAX = 600_000;

interface Copy {
	id: string;
	agent: string;
	cwd: string;
	lines: Raw[];
}

/** Written once per turn, from the tail: the cost does not grow with the conversation. */
export function keepCopy(store: Store, { lines, ...about }: Copy): void {
	const kept: string[] = [];
	let from = lines.length;
	for (let size = 200; from > 0; from--) {
		const line = JSON.stringify(lines[from - 1]);
		size += line.length + 1;
		if (size > CACHE_MAX) break;
		kept.push(line);
	}
	kept.reverse();
	// Half a turn says nothing true: start at the next one.
	let skip = 0;
	const cut = lines[from - 1]?.turn;
	while (cut !== undefined && lines[from + skip]?.turn === cut) skip++;
	if (skip < kept.length) kept.splice(0, skip);
	if (!kept.length) return;
	try {
		store.setItem(CACHE, `${JSON.stringify(about).slice(0, -1)},"lines":[${kept.join(",")}]}`);
	} catch {
		// No room: the record is hostd's anyway.
	}
}

export function readCopy(store: Store, id: string): Copy | undefined {
	try {
		const held = JSON.parse(store.getItem(CACHE) ?? "null") as Copy | null;
		return held?.id === id ? held : undefined;
	} catch {
		return undefined;
	}
}
