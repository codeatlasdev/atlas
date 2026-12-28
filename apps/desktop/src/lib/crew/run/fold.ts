/**
 * Owns: one `crew_run` line or `crew_text` chunk folded into its task's turn. It loads with the first event, not at
 * startup: nothing of the chat is in the startup bundle.
 */
import { applyChunk, applyLine, type Turn } from "#lib/chat/model.ts";
import { parseChunk, parseLine, type Chunk } from "#lib/chat/wire.ts";

export { parseChunk, type Chunk };

export interface Folded {
	taskId: string;
	turn: Turn;
	/** An earlier line or chunk is missing. */
	gap: boolean;
}

export function foldLine(runs: ReadonlyMap<string, Turn>, raw: unknown): Folded | undefined {
	const line = parseLine(raw);
	if (!line) return;
	const prior = runs.get(line.turn);
	const out = applyLine({ turns: prior ? [prior] : [] }, line);
	return { taskId: line.turn, turn: out.thread.turns[0]!, gap: out.gap };
}

export function foldChunk(runs: ReadonlyMap<string, Turn>, chunk: Chunk): Folded {
	const prior = runs.get(chunk.turn);
	const out = applyChunk({ turns: prior ? [prior] : [] }, chunk);
	return { taskId: chunk.turn, turn: out.thread.turns[0]!, gap: out.gap };
}
