import { Marked, type Tokens } from "marked";
import { highlightCode } from "@lezer/highlight";
import { highlight } from "#lib/cm.ts";
import { m } from "#lib/i18n/m.ts";
import { languageOf } from "#lib/viewers/lang.ts";

const esc = (s: string) =>
	s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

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

/** The copy glyph of a code block's button (lucide `copy`): the markup is a string, so no component can draw it. */
const COPY_ICON =
	'<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="14" height="14" x="8" y="8" rx="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>';

/** A fenced block: syntax highlighted, with its language on the `<code>`; `copy` adds a copy button (its label). */
function codeBlock({ text: code, lang }: Tokens.Code, copy?: string): string {
	const l = (lang ?? "").split(/\s/)[0];
	const button = copy
		? `<button type="button" class="code-copy" aria-label="${esc(copy)}" title="${esc(copy)}">${COPY_ICON}</button>`
		: "";
	return `<pre class="code">${button}<code${l ? ` data-lang="${esc(l)}"` : ""}>${highlightToHtml(code, l)}</code></pre>\n`;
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

/** Renderer overrides for text that came over the network: raw HTML is text, only http(s)/mailto links work. */
const NETWORK_TEXT = {
	html: ({ text: raw }: Tokens.HTML | Tokens.Tag) => esc(raw),
	image: ({ text: alt }: Tokens.Image) => esc(alt),
	// The label is the rendered inline tokens (raw HTML inside it is escaped by `html`), never the label's source text.
	link(this: { parser: { parseInline(tokens: Tokens.Generic[]): string } }, { href, tokens }: Tokens.Link) {
		const label = this.parser.parseInline(tokens);
		return /^(https?:|mailto:)/i.test(href) ? `<a href="${esc(href)}">${label}</a>` : label;
	},
};

/**
 * What a crewmate wrote, as HTML for the chat. It is text an agent produced (from issues, web pages, webhooks), so it is
 * untrusted: raw HTML shows as text, images are dropped and only http(s) and mailto links work (`NETWORK_TEXT`). Each code
 * block carries a copy button; `onReplyClick` (crew/chat/replyClicks.ts) handles it and opens the links in the browser.
 */
export function renderReply(text: string): string {
	const copy = m.crew_chat_code_copy();
	const marked = new Marked({
		async: false,
		gfm: true,
		renderer: { ...NETWORK_TEXT, code: (token: Tokens.Code) => codeBlock(token, copy) },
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
