/**
 * Owns: what a copy puts on the clipboard. An answer goes as its markdown (`text/plain`) and as clean rich text
 * (`text/html`) together; a table as tab-separated text and as a table.
 */
import { m } from "#lib/i18n/m.ts";
import { renderClean } from "#lib/viewers/markdown.ts";
import { quoted } from "./find.ts";
import { viewTurn } from "./view.ts";
import type { TurnData } from "./rows.ts";

export interface Copied {
	plain: string;
	html?: string;
}

export const answerCopy = (markdown: string): Copied => ({ plain: markdown, html: renderClean(markdown) });

/** Every message of the person and every word of the agent, in order, as markdown. */
export function conversationMarkdown(turns: readonly TurnData[]): string {
	const out: string[] = [];
	for (const { input, turn } of turns) {
		const { blocks } = viewTurn(turn, input, { keepOpen: true });
		const said = blocks.flatMap((b) =>
			b.kind === "message"
				? [b.item.text.trim()]
				: b.kind === "sent" && b.joined
					? [quoted(b.sent.text)]
					: [],
		);
		if (input.sent)
			out.push(`## ${input.sent.author ?? m.chat_answer_copy_you()}\n\n${input.sent.text.trim()}`);
		if (input.whole) said.splice(-1, 1, input.whole.trim());
		if (said.length) out.push(`## ${m.chat_answer_copy_answer_heading()}\n\n${said.join("\n\n")}`);
	}
	return out.join("\n\n");
}

/** A table as the page draws it: tabs between cells for a spreadsheet, and the table without our marks. */
export function tableCopy(table: HTMLTableElement): Copied {
	const plain = [...table.rows]
		.map((row) => [...row.cells].map((c) => c.textContent!.trim().replace(/\s+/g, " ")).join("\t"))
		.join("\n");
	const clean = table.cloneNode(true) as HTMLTableElement;
	for (const node of clean.querySelectorAll("*"))
		for (const { name } of [...node.attributes])
			if (name !== "href" && name !== "align") node.removeAttribute(name);
	return { plain, html: `<table>${clean.innerHTML}</table>` };
}

/**
 * Must be called inside the press: WebKit writes to the clipboard only then, so nothing is awaited before the write.
 * The blobs are made here, not fetched, which the app's CSP allows. A webview with no `ClipboardItem` gets the text.
 */
export function writeClipboard({ plain, html }: Copied): Promise<void> {
	const text = () => navigator.clipboard.writeText(plain);
	if (html === undefined || typeof ClipboardItem === "undefined" || !navigator.clipboard.write) return text();
	const item = new ClipboardItem({
		"text/plain": new Blob([plain], { type: "text/plain" }),
		"text/html": new Blob([html], { type: "text/html" }),
	});
	return navigator.clipboard.write([item]).catch(text);
}
