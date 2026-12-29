/** Owns: find in a chat. It searches the rows of the thread, drawn or not, not the page: the thread is windowed. */
import type { Row } from "./rows.ts";

function textOf(row: Row): string {
	if (row.kind !== "block") return "";
	const b = row.block;
	switch (b.kind) {
		case "sent":
			return b.sent.text;
		// Emphasis and code marks are not on the screen.
		case "message":
			return b.item.text.replace(/\*\*|`/g, "");
		case "plan":
			return b.items.map((i) => i.text).join("\n");
		case "question":
			return [b.ask.question, ...b.ask.options.map((o) => o.title), b.ask.answer?.text ?? ""].join("\n");
		case "error":
			return `${b.error.title}\n${b.error.detail ?? ""}`;
		default:
			return "";
	}
}

/** The keys of the rows that hold `query`, in order. */
export function findRows(rows: readonly Row[], query: string): string[] {
	const wanted = query.trim().toLocaleLowerCase();
	if (!wanted) return [];
	return rows.flatMap((row) => (textOf(row).toLocaleLowerCase().includes(wanted) ? [row.key] : []));
}

/** Where `query` is in what is drawn of a row. */
export function rangesOf(node: Node, query: string): Range[] {
	const wanted = query.trim().toLocaleLowerCase();
	const out: Range[] = [];
	const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
	for (let n = walker.nextNode() as Text | null; n && wanted; n = walker.nextNode() as Text | null) {
		const text = n.data.toLocaleLowerCase();
		for (let at = text.indexOf(wanted); at >= 0; at = text.indexOf(wanted, at + wanted.length)) {
			const range = document.createRange();
			range.setStart(n, at);
			range.setEnd(n, Math.min(at + wanted.length, n.length));
			out.push(range);
		}
	}
	return out;
}

/** A selection as a markdown quote. */
export const quoted = (text: string) =>
	text
		.trim()
		.split("\n")
		.map((line) => (line ? `> ${line}` : ">"))
		.join("\n");
