import { Marked, type Token, type Tokens } from "marked";
import { highlightCode } from "@lezer/highlight";
import { highlight } from "#lib/cm.ts";
import { m } from "#lib/i18n/m.ts";
import { languageOf } from "#lib/viewers/lang.ts";
import { esc, replyMarks, shapedHtml } from "#lib/viewers/replyMarks.ts";

let styled = false;

/**
 * The class names `highlightCode` emits only have rules once the HighlightStyle's StyleModule is in the page, which
 * an editor view does when it mounts. Markdown rendered with no editor open (the crew chat, hover docs) adds the
 * rules itself, once.
 */
function mountHighlightStyles() {
	if (styled || typeof document === "undefined" || !highlight.module) return;
	styled = true;
	const el = document.createElement("style");
	el.textContent = highlight.module.getRules();
	document.head.append(el);
}

/** Code to HTML using the editor's own syntax colors (`--cm-syn-*` via the shared HighlightStyle). */
function highlightToHtml(code: string, lang: string): string {
	const language = languageOf(lang);
	if (!language) return esc(code);
	mountHighlightStyles();
	let out = "";
	highlightCode(
		code,
		language.parser.parse(code),
		highlight,
		(text, classes) => {
			out += classes ? `<span class="${classes}">${esc(text)}</span>` : esc(text);
		},
		() => (out += "\n"),
	);
	return out;
}

/** True for URLs that must not be rewritten to a file read. */
const ABSOLUTE = /^([a-z][a-z0-9+.-]*:|#|\/\/)/i;

/** Resolve `rel` against the markdown file's directory (`dir` relative to the worktree root). */
export function resolveRelative(dir: string, rel: string): string {
	const out = dir ? dir.split("/") : [];
	for (const seg of rel.split(/[?#]/)[0].split("/")) {
		if (seg === "..") out.pop();
		else if (seg && seg !== ".") out.push(seg);
	}
	return out.join("/");
}

/** Lucide glyphs of the buttons of a reply: the markup is a string, so no component can draw them. */
const icon = (paths: string) =>
	`<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`;
const COPY_ICON = icon(
	'<rect width="14" height="14" x="8" y="8" rx="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>',
);
const WRAP_ICON = icon(
	'<path d="M3 6h18"/><path d="M3 12h15a3 3 0 1 1 0 6h-4"/><path d="m16 16-2 2 2 2"/><path d="M3 18h7"/>',
);

const SOURCE_ICON = icon('<path d="m18 16 4-4-4-4"/><path d="m6 8-4 4 4 4"/><path d="m14.5 4-5 16"/>');

const button = (cls: string, label: string, glyph: string, extra = "") =>
	`<button type="button" class="${cls}" aria-label="${esc(label)}" title="${esc(label)}"${extra}>${glyph}</button>`;

const fenceLang = (lang: string | undefined) => (lang ?? "").split(/\s/)[0]!;

/** A fenced block: syntax highlighted, with its language on the `<code>`. */
function codeBlock({ text: code, lang }: Tokens.Code): string {
	const l = fenceLang(lang);
	return `<pre class="code"><code${l ? ` data-lang="${esc(l)}"` : ""}>${highlightToHtml(code, l)}</code></pre>\n`;
}

/** The same block in a reply: a line with its language, the wrap toggle and copy above it. */
function replyCode(token: Tokens.Code): string {
	const l = fenceLang(token.lang);
	const tools =
		button("code-wrap", m.chat_answer_code_wrap(), WRAP_ICON, ' aria-pressed="false"') +
		button("code-copy", m.crew_chat_code_copy(), COPY_ICON);
	const diagram = l.toLowerCase() === "mermaid";
	const source = diagram
		? button("code-source", m.chat_answer_diagram_source(), SOURCE_ICON, ' aria-pressed="false"')
		: "";
	return `<div class="code-block"${diagram ? ' data-lang="mermaid"' : ""}><div class="code-head"><span class="code-lang">${esc(l)}</span>${source}${tools}</div>${codeBlock(token)}</div>\n`;
}

/**
 * Render markdown to HTML. Relative image sources become `data-src` (resolved to the file's
 * directory) so the viewer can load them through hostd; code blocks are syntax highlighted.
 */
export function renderMarkdown(text: string, dir: string, untrusted = false): string {
	const marked = new Marked({
		async: false,
		gfm: true,
		renderer: {
			code: codeBlock,
			image({ href, title, text: alt }: Tokens.Image) {
				const t = title ? ` title="${esc(title)}"` : "";
				if (ABSOLUTE.test(href)) return `<img src="${esc(href)}" alt="${esc(alt)}"${t}>`;
				return `<img data-src="${esc(resolveRelative(dir, decodeURI(href)))}" alt="${esc(alt)}"${t}>`;
			},
			// Language-server docs are third-party text: raw HTML shows as text, images are dropped and
			// links are inert (the tooltip is not a browser).
			...(untrusted && {
				html: ({ text: raw }: Tokens.HTML | Tokens.Tag) => esc(raw),
				image: ({ text: alt }: Tokens.Image) => esc(alt),
				link: ({ text: label }: Tokens.Link) => esc(label),
			}),
		},
	});
	return marked.parse(text) as string;
}

/** Renderer overrides for text that came over the network: raw HTML is text but for what only shapes words, only http(s)/mailto links work. */
const NETWORK_TEXT = {
	html: ({ text: raw }: Tokens.HTML | Tokens.Tag) => shapedHtml(raw),
	image: ({ text: alt }: Tokens.Image) => esc(alt),
	// The label is the rendered inline tokens (raw HTML inside it is escaped by `html`), never the label's source text.
	link(this: { parser: { parseInline(tokens: Tokens.Generic[]): string } }, { href, tokens }: Tokens.Link) {
		// A picture in a link is only its words: a link holds no other.
		const label = this.parser.parseInline(tokens).replace(/<\/?a\b[^>]*>/g, "");
		return /^(https?:|mailto:)/i.test(href) ? `<a href="${esc(href)}">${label}</a>` : label;
	},
};

/**
 * A picture in a reply. One of the web is a link, never fetched: loading it would tell its server who reads. One on disk
 * is named by `data-image`, for a place that can read the file to draw (`chat/paths.ts`).
 */
function replyImage({ href, text: alt }: Tokens.Image): string {
	if (/^https?:/i.test(href)) return `<a href="${esc(href)}">${esc(alt || href)}</a>`;
	const name = esc(alt || href.split(/[\\/]/).at(-1)!);
	return /^(?!file:)[a-z][a-z0-9+.-]+:/i.test(href) ? name : `<span data-image="${esc(href)}">${name}</span>`;
}

/**
 * What a crewmate wrote, as HTML for the chat. It is text an agent produced (from issues, web pages, webhooks), so it is
 * untrusted: raw HTML shows as text, no image is loaded (`replyImage`) and only http(s) and mailto links work (`NETWORK_TEXT`). Each code
 * block carries a copy button; `onReplyClick` (crew/chat/replyClicks.ts) handles it and opens the links in the browser.
 */
const reply = new Marked(
	{ async: false, gfm: true, renderer: { ...NETWORK_TEXT, image: replyImage, code: replyCode } },
	replyMarks,
);

/** The top-level blocks of a reply, as `renderReply` cuts it. */
export const replyBlocks = (text: string): Token[] => reply.lexer(text);

export function renderReply(text: string): string {
	// Raw HTML is text and code is escaped, so every `<table>` here is one the renderer made.
	const table = `<div class="table-block">${button("table-copy", m.chat_answer_table_copy(), COPY_ICON)}<table>`;
	return (reply.parse(text) as string).replaceAll("<table>", table).replaceAll("</table>", "</table></div>");
}

/**
 * What a crewmate wrote, as the clipboard's rich text: the same safe rules as `renderReply`, with no classes and no
 * buttons. A checkbox is a character, since an editor drops an `<input>` it is pasted.
 */
export function renderClean(text: string): string {
	const marked = new Marked({
		async: false,
		gfm: true,
		renderer: {
			...NETWORK_TEXT,
			code: ({ text: code }: Tokens.Code) => `<pre><code>${esc(code)}</code></pre>\n`,
			checkbox: ({ checked }: Tokens.Checkbox) => (checked ? "\u2611 " : "\u2610 "),
		},
	});
	return marked.parse(text) as string;
}

/**
 * One changelog bullet's markdown as HTML (code spans, emphasis, links). Inline when it is one
 * paragraph; block when it carries a nested list or several paragraphs.
 */
export function renderNote(text: string): string {
	const marked = new Marked({ async: false, gfm: true, renderer: NETWORK_TEXT });
	return (/\n\s*([-*]\s|\n)/.test(text) ? marked.parse(text) : marked.parseInline(text)) as string;
}
