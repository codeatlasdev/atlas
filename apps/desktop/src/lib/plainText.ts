/** A line that opens a block of its own: a heading, a list item or a quote; the marker is dropped. */
const BLOCK = /^\s{0,3}(#{1,6}\s+|[-*+]\s+|\d+[.)]\s+|>\s?)/;
/** A block ending like this ends a sentence: the next one just follows it. */
const SENTENCE_END = /[.!?:;…]$/;

/**
 * Markdown as the text a reader would see, on one line: headings, list and quote markers and code fences are dropped,
 * links keep their label, code spans their content, bold and italic lose their markers. Blocks (a heading, a list item, a
 * paragraph) that do not end a sentence are set apart with " · ", so a heading does not run into the sentence under it;
 * the lines of one paragraph join with a space. For surfaces that cannot render HTML: the "Updated to X" card, a
 * notification, a crewmate's one-line preview in the sidebar.
 */
export function plainText(markdown: string): string {
	const blocks: string[] = [];
	let lines: string[] = [];
	let quote = false;
	const end = () => {
		const text = inline(lines.join(" "));
		if (text) blocks.push(text);
		lines = [];
		quote = false;
	};
	for (const line of markdown.split("\n")) {
		if (!line.trim() || /^\s*```/.test(line)) {
			end();
			continue;
		}
		const marker = BLOCK.exec(line)?.[1];
		const isQuote = marker?.startsWith(">") ?? false;
		// A quote's lines are one block; any other marker opens a new one, and a heading is a block alone.
		if (marker && !(isQuote && quote)) end();
		lines.push(marker ? line.slice(line.indexOf(marker) + marker.length) : line);
		quote = isQuote;
		if (marker?.startsWith("#")) end();
	}
	end();
	return blocks.reduce(
		(out, b, i) => (i === 0 ? b : `${out}${SENTENCE_END.test(out) ? " " : " · "}${b}`),
		"",
	);
}

/** One block's inline markdown as plain text. */
function inline(text: string): string {
	return (
		text
			.replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
			.replace(/`([^`]*)`/g, "$1")
			// A span cut off by a preview's length limit has no closing tick: the text stays, the tick goes.
			.replace(/`/g, "")
			.replace(/(\*\*|__)(.+?)\1/g, "$2")
			.replace(/(^|[\s(])[*_]([^*_\s][^*_]*?)[*_](?=$|[\s).,;:!?])/g, "$1$2")
			.replace(/\s+/g, " ")
			.trim()
	);
}
