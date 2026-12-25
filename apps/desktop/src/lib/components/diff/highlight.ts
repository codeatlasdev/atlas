/** Syntax highlighting of diff hunks with the editor's own lezer highlighter, keyed `path#hunkIndex` → HTML per line. */

import type { FileDiff } from "#lib/api.ts";
import { fileType } from "#lib/viewers/fileType.ts";
import { highlightLines } from "#lib/viewers/rich/highlight.ts";

/** Lines parsed in one go: about 10 ms, so the page keeps answering while a long hunk is coloured. */
export const SLICE = 2000;

/**
 * Highlight each hunk of `f`, handing it to `set` as it is done (stops on the first failure). A long hunk is parsed
 * in slices with a task in between (a string or comment that crosses a slice edge loses its colour there). `alive`
 * turns false once the diff was replaced.
 */
export async function highlightFile(
	f: FileDiff,
	set: (key: string, html: string[]) => void,
	alive: () => boolean = () => true,
) {
	const lang = fileType(f.path).lang;
	if (!lang || f.binary) return;
	for (const [i, h] of f.hunks.entries()) {
		const html: string[] = [];
		try {
			for (let at = 0; at < h.lines.length; at += SLICE) {
				if (at) await new Promise((r) => setTimeout(r, 0));
				if (!alive()) return;
				const code = h.lines.slice(at, at + SLICE).map((l) => l.text);
				for (const line of await highlightLines(code.join("\n"), lang)) html.push(line);
			}
		} catch {
			return;
		}
		if (!alive()) return;
		set(`${f.path}#${i}`, html);
	}
}
