/**
 * Owns: a message as one HTML string per top-level block, drawn by the app's one safe renderer for agent text
 * (`renderReply`: raw HTML is text, images are dropped, only web links work). A streaming message grows at its tail, so
 * every closed block keeps its string (and its DOM) and only the open one is lexed and drawn again.
 */
import type { Token } from "marked";
import { renderReply, replyBlocks } from "#lib/viewers/markdown.ts";

/**
 * The result always equals rendering the whole text. A text that does not extend the previous one starts over. A
 * reference definition (`[a]: url`) rewrites blocks that came before it, so such a text is drawn whole.
 */
export function safeBlocks(): (text: string) => string[] {
	let raw = "";
	let closed: string[] = [];
	return (text) => {
		if (text.includes("\r")) text = text.replace(/\r\n?/g, "\n");
		const reuse = raw !== "" && text.startsWith(raw);
		if (!reuse) ((raw = ""), (closed = []));
		const tokens: Token[] = replyBlocks(text.slice(raw.length));
		if (tokens.some((t) => t.type === "def")) {
			((raw = ""), (closed = []));
			return [renderReply(text)];
		}
		const open = tokens.findLastIndex((t) => t.type !== "space");
		for (let i = 0; i < open; i++) {
			const t = tokens[i]!;
			raw += t.raw;
			if (t.type !== "space") closed.push(renderReply(t.raw));
		}
		return open < 0 ? closed.slice() : [...closed, renderReply(text.slice(raw.length))];
	};
}
