/**
 * DiffView as a flat list of rows for `VirtualList`: file header, hunk header, a table of at most `CHUNK` lines,
 * a note for a binary file. A hunk of 20k lines is therefore a few hundred small rows, not one node tree, and the
 * list only mounts the ones near the viewport.
 */
import type { DiffHunk, FileDiff } from "#lib/api.ts";

/** Lines per table row: small enough that one row is cheap to mount, big enough to keep the row count low. */
export const CHUNK = 60;

export type DiffRow =
	| { kind: "file"; key: string; f: FileDiff }
	| { kind: "binary"; key: string; f: FileDiff }
	| { kind: "hunk"; key: string; f: FileDiff; hunk: DiffHunk; hi: number }
	| {
			kind: "table";
			key: string;
			f: FileDiff;
			hunk: DiffHunk;
			hi: number;
			tokens: string[] | undefined;
			/** Columns of the whole hunk's longest line: every table of the hunk is this wide, so they scroll alike. */
			cols: number;
	  };

/** Matches what takes other than one column in the monospace font: tabs, East Asian wide characters, emoji. */
const UNEVEN = /[\t\u1100-\u115f\u2e80-\u9fff\uac00-\ud7a3\ud800-\udfff\uf900-\ufaff\uff00-\uff60]/;

/** Columns `text` takes after the one-character sign, tabs stopping every 8 (the browser's `tab-size`). */
function columns(text: string): number {
	if (!UNEVEN.test(text)) return text.length + 1;
	let col = 1;
	for (const ch of text) col += ch === "\t" ? 8 - (col % 8) : UNEVEN.test(ch) ? 2 : 1;
	return col;
}

/** `diffRows` runs again for every highlighted batch; a hunk's lines are measured once. */
const widths = new WeakMap<DiffHunk, number>();
function widest(hunk: DiffHunk): number {
	let w = widths.get(hunk);
	if (w === undefined) {
		w = hunk.lines.reduce((max, l) => Math.max(max, columns(l.text)), 0);
		widths.set(hunk, w);
	}
	return w;
}

/** `tokens` is keyed `path#hunkIndex` and holds highlighted HTML per line of that hunk. */
export function diffRows(files: readonly FileDiff[], tokens: Record<string, string[]> = {}): DiffRow[] {
	const out: DiffRow[] = [];
	for (const f of files) {
		out.push({ kind: "file", key: `f:${f.path}`, f });
		if (f.binary) out.push({ kind: "binary", key: `b:${f.path}`, f });
		f.hunks.forEach((hunk, hi) => {
			out.push({ kind: "hunk", key: `h:${f.path}#${hi}`, f, hunk, hi });
			const tk = tokens[`${f.path}#${hi}`];
			const cols = widest(hunk);
			for (let at = 0; at < hunk.lines.length; at += CHUNK) {
				const piece =
					hunk.lines.length <= CHUNK ? hunk : { ...hunk, lines: hunk.lines.slice(at, at + CHUNK) };
				out.push({
					kind: "table",
					key: `t:${f.path}#${hi}:${at}`,
					f,
					hunk: piece,
					hi,
					tokens: tk && (hunk.lines.length <= CHUNK ? tk : tk.slice(at, at + CHUNK)),
					cols,
				});
			}
		});
	}
	return out;
}

export const fileRowIndex = (rows: readonly DiffRow[], path: string) =>
	rows.findIndex((r) => r.kind === "file" && r.f.path === path);
