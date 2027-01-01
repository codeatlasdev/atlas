/**
 * Owns: what an agent writes besides plain markdown, for the chat's renderer: formulas, folds, callouts, blocks in a tag
 * of their own (`<completion-audit>`) and the few inline tags that only shape text. Nothing else of HTML is ever drawn.
 *
 * A block that is still open (its end was not written yet) takes the rest of the text, so a streamed answer draws the
 * same at every step as it does whole (`chat/blocks.ts`).
 */
import type { MarkedExtension, Token, TokenizerThis, RendererThis, Tokens } from "marked";
import { m } from "#lib/i18n/m.ts";

export const esc = (s: string) =>
	s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

const SHAPES = /(<\/?(?:kbd|sub|sup|mark|b|strong|i|em|u|s|del|ins|small)>|<br ?\/?>)/i;

/** Raw HTML as text, but for tags with no attribute that only shape the words. */
export const shapedHtml = (raw: string) =>
	raw
		.split(SHAPES)
		.map((part, i) => (i % 2 ? part.toLowerCase() : esc(part)))
		.join("");

/** Names a page knows: such a tag is somebody's markup, not a block an agent named. */
const HTML_NAME =
	/^(a|abbr|address|area|article|aside|audio|b|base|bdi|bdo|blockquote|body|br|button|canvas|caption|cite|code|col|colgroup|data|datalist|dd|del|details|dfn|dialog|div|dl|dt|em|embed|fieldset|figcaption|figure|footer|form|h[1-6]|head|header|hgroup|hr|html|i|iframe|img|input|ins|kbd|label|legend|li|link|main|map|mark|math|menu|meta|meter|nav|noscript|object|ol|optgroup|option|output|p|param|picture|pre|progress|q|rp|rt|ruby|s|samp|script|search|section|select|slot|small|source|span|strong|style|sub|summary|sup|svg|table|tbody|td|template|textarea|tfoot|th|thead|time|title|tr|track|u|ul|var|video|wbr)$/;

/** `completion-audit` is "Completion audit". */
const inWords = (name: string) => {
	const words = name.replace(/[-_]+/g, " ").trim();
	return words.charAt(0).toLocaleUpperCase() + words.slice(1);
};

const ROW = /^ {0,3}([\w][\w -]{0,39}):(?:[ \t]+(.*))?$/;

/** The lines of a tagged block when each is `key: value`. */
function rowsOf(inside: string): [string, string][] | undefined {
	const lines = inside.split("\n").filter((l) => l.trim());
	const rows = lines.map((l) => ROW.exec(l));
	if (!rows.length || rows.some((r) => !r)) return undefined;
	return rows.map((r) => [r![1]!, (r![2] ?? "").trim()]);
}

interface Tagged extends Tokens.Generic {
	type: "tagged";
	name: string;
	rows: { key: string; values: Token[][]; raw: string }[];
}
interface Fold extends Tokens.Generic {
	type: "fold";
	title: Token[];
}
interface Formula extends Tokens.Generic {
	tex: string;
	display: boolean;
}

/** Where the element opened at the start of `src` ends; the whole text while it is open. */
function endOf(src: string, name: string, from: number): { inside: number; end: number } {
	const marks = new RegExp(`<(/?)${name}>`, "gi");
	marks.lastIndex = from;
	let depth = 1;
	for (let at; (at = marks.exec(src));) {
		depth += at[1] ? -1 : 1;
		if (!depth) return { inside: at.index, end: marks.lastIndex };
	}
	return { inside: src.length, end: src.length };
}

const fold = {
	name: "fold",
	level: "block" as const,
	start: (src: string) => /(?:^|\n) {0,3}<details>/i.exec(src)?.index,
	tokenizer(this: TokenizerThis, src: string): Fold | undefined {
		const open = /^ {0,3}<details>\s*(?:<summary>([\s\S]*?)<\/summary>)?/i.exec(src);
		if (!open) return undefined;
		const { inside, end } = endOf(src, "details", open[0].length);
		const raw = src.slice(0, end) + (/^[ \t]*\n/.exec(src.slice(end))?.[0] ?? "");
		const title = (open[1] ?? "").trim().replace(/\s+/g, " ");
		const text = src.slice(open[0].length, inside);
		return {
			type: "fold",
			raw,
			title: this.lexer.inlineTokens(title),
			tokens: this.lexer.blockTokens(text, []),
		};
	},
	renderer(this: RendererThis, token: Tokens.Generic): string {
		const t = token as Fold;
		const title = this.parser.parseInline(t.title).replace(/<\/?a\b[^>]*>/g, "");
		return `<details class="fold"><summary>${title || esc(m.common_details())}</summary><div>${this.parser.parse(t.tokens!)}</div></details>\n`;
	},
};

const OPEN_TAG = /^ {0,3}<([a-z][a-z0-9_-]{1,40})>/;

const tagged = {
	name: "tagged",
	level: "block" as const,
	start: (src: string) => /(?:^|\n) {0,3}<[a-z][a-z0-9_-]{1,40}>/.exec(src)?.index,
	tokenizer(this: TokenizerThis, src: string): Tagged | undefined {
		const open = OPEN_TAG.exec(src);
		if (!open || HTML_NAME.test(open[1]!)) return undefined;
		const name = open[1]!;
		const { inside, end } = endOf(src, name, open[0].length);
		const after = /^[ \t]*(?:\n|$)/.exec(src.slice(end));
		// Alone on its line, or closed on the same one with nothing after it: in the middle of words it is words.
		const alone = /^[ \t]*\n/.test(src.slice(open[0].length));
		if (!alone && (inside === src.length || src.slice(0, inside).includes("\n"))) return undefined;
		if (!after) return undefined;
		const text = src.slice(open[0].length, inside);
		const rows = (rowsOf(text) ?? []).map(([key, value]) => ({
			key,
			raw: value,
			values: value
				.split(/;\s+/)
				.filter(Boolean)
				.map((v) => this.lexer.inlineTokens(v)),
		}));
		return {
			type: "tagged",
			raw: src.slice(0, end) + after[0],
			name,
			rows,
			tokens: rows.length ? [] : this.lexer.blockTokens(text, []),
		};
	},
	renderer(this: RendererThis, token: Tokens.Generic): string {
		const t = token as Tagged;
		const said = ({ values, raw }: Tagged["rows"][number]) => {
			if (!raw || /^none$/i.test(raw)) return `<span class="none">${esc(raw || "–")}</span>`;
			if (/^[A-Z][A-Z_]{1,23}$/.test(raw))
				return `<span class="pill">${esc(raw.replaceAll("_", " "))}</span>`;
			const each = values.map((v) => this.parser.parseInline(v));
			return each.length > 1 ? `<ul>${each.map((v) => `<li>${v}</li>`).join("")}</ul>` : each[0]!;
		};
		const body = t.rows.length
			? `<dl>${t.rows.map((r) => `<div><dt>${esc(inWords(r.key))}</dt><dd>${said(r)}</dd></div>`).join("")}</dl>`
			: this.parser.parse(t.tokens!);
		const title = esc(inWords(t.name));
		return `<section class="tagged" aria-label="${title}"><div class="tagged-title">${title}</div>${body}</section>\n`;
	},
};

/** Drawn by `chat/drawings.ts` once its library is there; until then, and when it cannot be read, its own source. */
function formula(token: Tokens.Generic): string {
	const { tex, display } = token as Formula;
	return `<span class="formula" data-tex="${esc(tex)}"${display ? " data-display" : ""}>${esc(tex)}</span>`;
}

const formulaBlock = {
	name: "formulaBlock",
	level: "block" as const,
	start: (src: string) => /(?:^|\n) {0,3}(?:\$\$|\\\[)/.exec(src)?.index,
	tokenizer(src: string): Formula | undefined {
		// No empty line in it: what follows one is never part of a formula.
		const at =
			/^ {0,3}\$\$((?:(?!\$\$|\n[ \t]*\n)[\s\S])+)(?:\$\$[ \t]*(?:\n|$)|$)/.exec(src) ??
			/^ {0,3}\\\[((?:(?!\\\]|\n[ \t]*\n)[\s\S])+)(?:\\\][ \t]*(?:\n|$)|$)/.exec(src);
		if (!at?.[1]!.trim()) return undefined;
		return { type: "formulaBlock", raw: at[0], tex: at[1]!.trim(), display: true };
	},
	renderer: (token: Tokens.Generic) => `<div class="formula-line">${formula(token)}</div>\n`,
};

const formulaInline = {
	name: "formulaInline",
	level: "inline" as const,
	start: (src: string) => /\$|\\[([]/.exec(src)?.index,
	tokenizer(src: string): Formula | undefined {
		const shown = /^\$\$([^$\n]+)\$\$/.exec(src) ?? /^\\\[([^\n]+?)\\\]/.exec(src);
		// Money is no formula: nothing but ink touches the marks inside, and no letter or digit follows.
		const within =
			/^\$(?![\s$])((?:\\.|[^$\\\n`])+?)(?<!\s)\$(?![\w$])/.exec(src) ?? /^\\\(([^\n]+?)\\\)/.exec(src);
		const at = shown ?? within;
		if (!at) return undefined;
		return { type: "formulaInline", raw: at[0], tex: at[1]!.trim(), display: !!shown };
	},
	renderer: formula,
};

const GLYPHS = {
	note: '<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>',
	tip: '<path d="M15 14c.2-1 .7-1.7 1.5-2.5 1-.9 1.5-2.2 1.5-3.5A6 6 0 0 0 6 8c0 1 .2 2.2 1.5 3.5.7.7 1.3 1.5 1.5 2.5"/><path d="M9 18h6"/><path d="M10 22h4"/>',
	important:
		'<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/><path d="M12 7v4"/><path d="M12 14h.01"/>',
	warning:
		'<path d="m21.7 18-8-14a2 2 0 0 0-3.5 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.7-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>',
	caution:
		'<path d="M7.9 2h8.2L22 7.9v8.2L16.1 22H7.9L2 16.1V7.9z"/><path d="M12 8v4"/><path d="M12 16h.01"/>',
};
const TITLES: Record<keyof typeof GLYPHS, () => string> = {
	note: () => m.chat_answer_note(),
	tip: () => m.chat_answer_tip(),
	important: () => m.chat_answer_important(),
	warning: () => m.chat_answer_warning(),
	caution: () => m.chat_answer_caution(),
};
const ALERT = /^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\][ \t]*(?:\n|$)/i;

const callout = {
	name: "callout",
	level: "block" as const,
	start: (src: string) => /(?:^|\n) {0,3}> ?\[!/.exec(src)?.index,
	tokenizer(this: TokenizerThis, src: string): Tokens.Generic | undefined {
		const at = /^(?: {0,3}>[^\n]*(?:\n|$))+/.exec(src);
		const text = at?.[0].replace(/^ {0,3}> ?/gm, "");
		const kind = text && ALERT.exec(text);
		if (!at || !kind) return undefined;
		const tokens = this.lexer.blockTokens(text.slice(kind[0].length), []);
		return { type: "callout", raw: at[0], kind: kind[1]!.toLowerCase(), tokens };
	},
	renderer(this: RendererThis, token: Tokens.Generic): string {
		const kind = token.kind as keyof typeof GLYPHS;
		const glyph = `<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${GLYPHS[kind]}</svg>`;
		return `<div class="callout" data-kind="${kind}" role="note"><div class="callout-title">${glyph}${esc(TITLES[kind]())}</div>${this.parser.parse(token.tokens!)}</div>\n`;
	},
};

export const replyMarks: MarkedExtension = {
	extensions: [fold, tagged, callout, formulaBlock, formulaInline],
};
