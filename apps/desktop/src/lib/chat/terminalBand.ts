/**
 * Owns: the band of a session back from a terminal. The turns said there, after turns said here, are one row that
 * counts them and unfolds. A conversation that is only terminal history is not folded away. Pure.
 */
import type { Row, TurnData } from "./rows.ts";
import { categoryOf } from "./tools.ts";

/** Files a run of turns changed. A terminal's history names a call's file, not its changes. */
function filesIn(run: readonly TurnData[]): number {
	const files = new Set<string>();
	for (const { turn } of run)
		for (const i of turn?.items ?? []) {
			if (i.kind !== "tool" || i.status === "failed") continue;
			for (const f of i.files) files.add(f.path);
			if (!i.files.length && i.summary && categoryOf(i.tool, i.verb) === "edit") files.add(i.summary);
		}
	return files.size;
}

export function banded(rows: Row[], turns: readonly TurnData[], open: ReadonlySet<string>): Row[] {
	const runs = new Map<string, TurnData[]>();
	let run: TurnData[] | undefined;
	let here = false;
	for (const data of turns) {
		if (!data.input.terminal) {
			here = true;
			run = undefined;
		} else if (here) {
			if (!run) runs.set(data.input.id, (run = []));
			run.push(data);
		}
	}
	if (!runs.size) return rows;
	const folded = new Set<string>();
	const bands = new Map<string, Row>();
	for (const [first, of] of runs) {
		const key = `band:${first}`;
		bands.set(first, { key, turn: first, kind: "band", band: { turns: of.length, files: filesIn(of) } });
		if (!open.has(key)) for (const d of of) folded.add(d.input.id);
	}
	const out: Row[] = [];
	for (const row of rows) {
		const band = bands.get(row.turn);
		if (band) {
			out.push(band);
			bands.delete(row.turn);
		}
		if (!folded.has(row.turn)) out.push(row);
	}
	return out;
}
