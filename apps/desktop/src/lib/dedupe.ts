/**
 * One item per key, in first-seen order: what a keyed `{#each}` over file content, server data or model output needs
 * (two equal keys throw `each_key_duplicate` and take the whole view down). Call it where the data enters (a parser,
 * a store), never in the markup. Without `merge` the first of equal keys stays, which is right only when they are
 * identical; when they can differ, `merge` states how both are kept.
 */
export function dedupeBy<T>(
	items: Iterable<T>,
	key: (item: T) => unknown = (item) => item,
	merge?: (kept: T, next: T) => T,
): T[] {
	const out = new Map<unknown, T>();
	for (const item of items) {
		const k = key(item);
		if (!out.has(k)) out.set(k, item);
		else if (merge) out.set(k, merge(out.get(k)!, item));
	}
	return [...out.values()];
}

/** For a `merge`: the distinct non-empty values of two fields, joined. */
export const joinDistinct = (a: string, b: string, sep = ", "): string =>
	a === b || !b ? a : !a ? b : a.split(sep).includes(b) ? a : `${a}${sep}${b}`;
