/**
 * Built-in "Format document" for files no language server formats. JSON is done in the page (stable key order);
 * every other language goes to the backend's `format_document` (cmds/format.rs), with the text, never the path,
 * so a remote workspace's file works too.
 */
import { invoke } from "@tauri-apps/api/core";
import { stripJsonc } from "#lib/viewers/rich/data.ts";

export interface FormatStyle {
	/** `"\t"` or N spaces, from `.editorconfig` / the editor's indent unit. */
	indent: string;
	/** Final newline (editorconfig `insert_final_newline`), default true. */
	finalNewline: boolean;
	/** `.editorconfig` `max_line_length`; the formatter's default (80) when absent. */
	width?: number;
}

/** The languages the backend formats; its command refuses any other. */
const NATIVE = new Set(
	"jsonc css scss less html vue yaml markdown javascript jsx typescript tsx graphql".split(" "),
);

/** Whether `formatText` can handle this language id. */
export const canFormat = (lang: string | null) => lang === "json" || (!!lang && NATIVE.has(lang));

/** Pretty-print JSON; throws SyntaxError with the parser's message when invalid. */
export function formatJson(text: string, style: FormatStyle): string {
	const out = JSON.stringify(JSON.parse(stripJsonc(text)), null, style.indent);
	return style.finalNewline ? out + "\n" : out;
}

/** Formatted text, or `null` when there is no built-in formatter for the language. Throws on a syntax error. */
export async function formatText(
	text: string,
	lang: string | null,
	style: FormatStyle,
): Promise<string | null> {
	if (lang === "json") return formatJson(text, style);
	if (!canFormat(lang)) return null;
	return invoke<string>("format_document", { text, lang, style });
}
