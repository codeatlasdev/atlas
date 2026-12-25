/** Syntax highlighting of diff hunks with the editor's own lezer highlighter, keyed `path#hunkIndex` → HTML per line. */

import type { FileDiff } from "#lib/api.ts";
import { fileType } from "#lib/viewers/fileType.ts";
import { highlightLines } from "#lib/viewers/rich/highlight.ts";

/** Lines parsed between two turns of the page: about 10 ms. */
export const SLICE = 2000;
/** What a hunk costs at least, in lines: thousands of tiny ones add up to as much work as one long one. */
const HUNK_COST = 20;

/**
 * Highlight every hunk of `files`, keyed `path#hunkIndex`. The page gets a task every `SLICE` lines, and the hunks
 * finished by then in one `set` (each `set` is a copy of the record and a redraw, so never one per hunk). A long hunk
 * is parsed in slices (a string or comment that crosses a slice edge loses its colour there). A file that fails stays
 * plain. `alive` turns false once the diff was replaced.
 */
export async function highlightFiles(
	files: readonly FileDiff[],
	set: (batch: Record<string, string[]>) => void,
	alive: () => boolean = () => true,
) {
	let batch: Record<string, string[]> = {};
	let spent = 0;
	const hand = () => {
		if (Object.keys(batch).length) set(batch);
		batch = {};
	};
	for (const f of files) {
		const lang = fileType(f.path).lang;
		if (!lang || f.binary) continue;
		try {
			for (const [i, h] of f.hunks.entries()) {
				const html: string[] = [];
				for (let at = 0; at < h.lines.length; at += SLICE) {
					if (spent >= SLICE) {
						if (!alive()) return;
						hand();
						await new Promise((r) => setTimeout(r, 0));
						spent = 0;
					}
					if (!alive()) return;
					const part = h.lines.slice(at, at + SLICE);
					for (const line of await highlightLines(part.map((l) => l.text).join("\n"), lang)) html.push(line);
					spent += Math.max(part.length, HUNK_COST);
				}
				batch[`${f.path}#${i}`] = html;
			}
		} catch {
			// This file stays plain; the next one may have a grammar that loads.
		}
	}
	if (alive()) hand();
}
