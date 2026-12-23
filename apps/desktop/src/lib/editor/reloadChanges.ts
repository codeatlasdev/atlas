/**
 * The changes that turn the buffer into the text now on disk, as small as is cheap: untouched lines stay untouched, so
 * the caret, the other selections, folds, scroll and undo history around them survive an external edit.
 */
export interface Change {
	from: number;
	to: number;
	insert: string;
}

/** Above this many cells the changed middle is replaced as one block. */
const MAX_CELLS = 1_000_000;

export function reloadChanges(a: string, b: string): Change[] {
	if (a === b) return [];
	let start = 0;
	const max = Math.min(a.length, b.length);
	while (start < max && a.charCodeAt(start) === b.charCodeAt(start)) start++;
	let end = 0;
	while (end < max - start && a.charCodeAt(a.length - 1 - end) === b.charCodeAt(b.length - 1 - end)) end++;
	// Widen to whole lines, then diff the lines of the middle: two edits far apart stay two changes.
	const from = a.lastIndexOf("\n", start - 1) + 1;
	const stop = (s: string) => {
		const nl = s.indexOf("\n", s.length - end);
		return nl < 0 ? s.length : nl + 1;
	};
	const aTo = stop(a);
	const bTo = stop(b);
	const x = a.slice(from, aTo).split(/(?<=\n)/);
	const y = b.slice(from, bTo).split(/(?<=\n)/);
	const n = x.length;
	const m = y.length;
	if (n * m > MAX_CELLS) return [{ from: start, to: a.length - end, insert: b.slice(start, b.length - end) }];
	const w = m + 1;
	const lcs = new Uint32Array((n + 1) * w);
	for (let i = n - 1; i >= 0; i--)
		for (let j = m - 1; j >= 0; j--)
			lcs[i * w + j] =
				x[i] === y[j] ? lcs[(i + 1) * w + j + 1] + 1 : Math.max(lcs[(i + 1) * w + j], lcs[i * w + j + 1]);
	const out: Change[] = [];
	let pos = from;
	let open: Change | undefined;
	for (let i = 0, j = 0; i < n || j < m;) {
		if (i < n && j < m && x[i] === y[j]) {
			open = undefined;
			pos += x[i].length;
			i++;
			j++;
			continue;
		}
		if (!open) out.push((open = { from: pos, to: pos, insert: "" }));
		if (j < m && (i >= n || lcs[i * w + j + 1] >= lcs[(i + 1) * w + j])) open.insert += y[j++];
		else {
			pos += x[i++].length;
			open.to = pos;
		}
	}
	return out.map(trim.bind(null, a));
}

/** Drop what a change keeps at both ends (one edited line is a few characters, not the line). */
function trim(a: string, c: Change): Change {
	let { from, to, insert } = c;
	let s = 0;
	while (from + s < to && s < insert.length && a[from + s] === insert[s]) s++;
	from += s;
	insert = insert.slice(s);
	let e = 0;
	while (to - e > from && e < insert.length && a[to - 1 - e] === insert[insert.length - 1 - e]) e++;
	return { from, to: to - e, insert: insert.slice(0, insert.length - e) };
}
