/** Owns: where the reader is in the transcript, apart from the DOM: the anchor that holds their place, and what is new. */
import type { Heights } from "#lib/virtual.ts";

export interface Anchor {
	key: string;
	/** How far the row's top is above (positive) or below (negative) the top edge of the view. */
	offset: number;
}

/** The rows on screen, top first: the first that survives a change holds the place. */
export function anchors(
	keys: readonly string[],
	heights: Heights,
	scrollTop: number,
	view: number,
): Anchor[] {
	const out: Anchor[] = [];
	for (let i = heights.at(scrollTop); i < keys.length; i++) {
		const top = heights.top(i);
		if (top > scrollTop + view) break;
		out.push({ key: keys[i]!, offset: scrollTop - top });
	}
	return out;
}

/** The scroll position that keeps the first surviving anchor where it was. */
export function restore(
	held: readonly Anchor[],
	keys: readonly string[],
	heights: Heights,
): number | undefined {
	for (const { key, offset } of held) {
		const i = keys.indexOf(key);
		if (i >= 0) return Math.max(0, heights.top(i) + offset);
	}
	return undefined;
}

/** How many rows below what the reader has seen are new. `quiet` rows (the live line, a fold) are not news. */
export function newSince(
	seen: ReadonlySet<string>,
	rows: readonly { key: string; quiet?: boolean }[],
): number {
	let n = 0;
	for (let i = rows.length - 1; i >= 0; i--) {
		const row = rows[i]!;
		if (seen.has(row.key)) break;
		if (!row.quiet) n++;
	}
	return n;
}
