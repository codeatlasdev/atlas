// Hardcoded user-facing text in the phone app (apps/mobile/lib, Dart): a string literal that sits where a person reads it,
// found on a real tokenizer (comments, raw and triple-quoted strings, `${..}` interpolation, adjacent literals). Flagged:
// the first argument of `Text(` / `SelectableText(`, and the value of a named argument that is words on screen
// (`label:`, `title:`, `tooltip:`, `hintText:`, `semanticsLabel:`, `message:` ...), through `const`, a ternary, `??`, `+` and
// adjacent literals. A call nested inside the argument is its own site. Not flagged: text without letters (outside
// `$interpolation`), generated code (`lib/l10n`, `lib/src/rust`), `core/demo` (it plays the computer's side of the protocol:
// host data, not app text) and a line carrying (or following one that carries) `// i18n-ignore: <reason>`.
import type { Found, Violation } from "../baseline.ts";
import { lineOf, readText, rel, walk } from "../util.ts";

export const DART_DIR = "apps/mobile/lib";

/** Generated code, and the demo host that speaks the computer's side of the protocol. */
const SKIPPED = [`${DART_DIR}/l10n/`, `${DART_DIR}/src/rust/`, `${DART_DIR}/core/demo/`];

/** Constructors whose first positional argument is text. */
const TEXT_WIDGETS = new Set(["Text", "SelectableText"]);

/** Named arguments whose value is words on screen (or read aloud by a screen reader). */
const NAMES = new Set([
	"label", "labelText", "tooltip", "hintText", "hint", "helperText", "errorText", "semanticsLabel", "semanticLabel", "title",
	"subtitle", "message", "caption", "description", "text", "prefixText", "suffixText", "counterText", "content", "body",
	"placeholder", "confirmLabel", "cancelLabel", "actionLabel", "heading", "headline", "summary", "detail", "why", "hintLabel",
]);

type Tok = { t: "str"; start: number; end: number; text: string } | { t: "id"; start: number; end: number; text: string } | { t: "p"; start: number; end: number; text: string };

const IDENT = /[A-Za-z_$][A-Za-z0-9_$]*/y;

/** End of the string literal that opens at `i` (a quote, or `r` + quote), and its literal text with interpolations cut out. */
function readString(src: string, i: number): { end: number; text: string } {
	let raw = false;
	if (src[i] === "r") {
		raw = true;
		i++;
	}
	const q = src[i];
	const triple = src.startsWith(q.repeat(3), i);
	const close = triple ? q.repeat(3) : q;
	i += close.length;
	let text = "";
	while (i < src.length && !src.startsWith(close, i)) {
		const c = src[i];
		if (!raw && c === "\\") {
			text += src[i + 1] === "n" || src[i + 1] === "t" ? " " : src[i + 1];
			i += 2;
		} else if (!raw && c === "$" && src[i + 1] === "{") {
			i = skipBraces(src, i + 1);
			text += "\u0000";
		} else if (!raw && c === "$" && /[A-Za-z_]/.test(src[i + 1] ?? "")) {
			IDENT.lastIndex = i + 1;
			i = IDENT.exec(src) ? IDENT.lastIndex : i + 1;
			text += "\u0000";
		} else if (!triple && c === "\n") {
			break; // unterminated: stop at the line end rather than swallowing the file
		} else {
			text += c;
			i++;
		}
	}
	return { end: Math.min(src.length, i + close.length), text };
}

/** The index after the `}` that closes the `{` at `i`; strings inside the braces are skipped whole. */
function skipBraces(src: string, i: number): number {
	let depth = 0;
	while (i < src.length) {
		const c = src[i];
		if (c === "'" || c === '"') i = readString(src, i).end;
		else {
			if (c === "{") depth++;
			else if (c === "}" && --depth === 0) return i + 1;
			i++;
		}
	}
	return i;
}

export function tokenize(src: string): Tok[] {
	const out: Tok[] = [];
	let i = 0;
	while (i < src.length) {
		const c = src[i];
		if (/\s/.test(c)) i++;
		else if (src.startsWith("//", i)) i = src.indexOf("\n", i) < 0 ? src.length : src.indexOf("\n", i);
		else if (src.startsWith("/*", i)) i = src.indexOf("*/", i) < 0 ? src.length : src.indexOf("*/", i) + 2;
		else if (c === "'" || c === '"' || ((c === "r") && (src[i + 1] === "'" || src[i + 1] === '"'))) {
			const s = readString(src, i);
			out.push({ t: "str", start: i, end: s.end, text: s.text });
			i = s.end;
		} else if (/[A-Za-z_$]/.test(c)) {
			IDENT.lastIndex = i;
			const m = IDENT.exec(src);
			const end = m ? IDENT.lastIndex : i + 1;
			out.push({ t: "id", start: i, end, text: src.slice(i, end) });
			i = end;
		} else {
			out.push({ t: "p", start: i, end: i + 1, text: c });
			i++;
		}
	}
	return out;
}

const hasLetters = (s: string) => /\p{L}/u.test(s.replaceAll("\u0000", ""));
const OPEN = "([{";
const CLOSE = ")]}";

/** The literals of the argument that starts at token `from` (up to its `,` or the bracket that closes the call). A call,
 * list or map inside the argument is skipped whole (a call is a site of its own); a plain parenthesised expression,
 * `(a ? 'x' : 'y')`, is read through. */
function argumentLiterals(toks: Tok[], from: number): Tok[] {
	const out: Tok[] = [];
	let skip = 0;
	let group = 0;
	for (let i = from; i < toks.length; i++) {
		const k = toks[i];
		if (k.t === "p" && OPEN.includes(k.text)) {
			if (k.text === "(" && skip === 0 && toks[i - 1]?.t !== "id") group++;
			else skip++;
		} else if (k.t === "p" && CLOSE.includes(k.text)) {
			if (skip > 0) skip--;
			else if (group > 0) group--;
			else break;
		} else if (k.t === "p" && (k.text === "," || k.text === ";") && skip === 0 && group === 0) {
			break;
		} else if (k.t === "str" && skip === 0) {
			out.push(k);
		}
	}
	return out;
}

/** Calls whose string argument is for a developer or a machine, never a person. */
const DEV_CALLS = new Set(["debugPrint", "print", "log", "debugPrintStack", "assert", "ArgumentError", "StateError", "FormatException", "UnsupportedError", "Exception", "UnimplementedError", "RangeError", "AssertionError"]);

/** Words a person reads: a capitalised word, two words with a space between, or an interpolation followed by a word
 * (`$n tools`). An identifier, a path, a unit suffix (`${n}s`) or a protocol token (`per_subject`, `owner/repo`) is not prose. */
const PROSE = /^\s*\p{Lu}\p{Ll}|\p{Ll}+ \p{L}+|\u0000 \p{L}{2}/u;

/** The `(` that opens the call whose argument list holds token `i`, and the name before it. */
function enclosingCall(toks: Tok[], i: number): string | undefined {
	let depth = 0;
	for (let j = i - 1; j >= 0; j--) {
		const k = toks[j];
		if (k.t !== "p") continue;
		if (CLOSE.includes(k.text)) depth++;
		else if (OPEN.includes(k.text)) {
			if (depth === 0) return k.text === "(" && toks[j - 1]?.t === "id" ? toks[j - 1].text : undefined;
			depth--;
		}
	}
	return undefined;
}

export function scanDartSource(source: string): Violation[] {
	const toks = tokenize(source);
	const lines = source.split("\n");
	const out: Violation[] = [];
	const seen = new Set<number>();
	const flag = (lit: Tok) => {
		if (seen.has(lit.start) || lit.t !== "str" || !hasLetters(lit.text)) return;
		const line = lineOf(source, lit.start);
		if (/i18n-ignore/.test(lines[line - 1] ?? "") || /i18n-ignore/.test(lines[line - 2] ?? "")) return;
		seen.add(lit.start);
		out.push({ line, text: lit.text.replaceAll("\u0000", "…").trim().replace(/\s+/g, " ").slice(0, 60) });
	};
	for (let i = 0; i < toks.length; i++) {
		const k = toks[i];
		// Text('..'), const Text('..').
		if (k.t === "id" && TEXT_WIDGETS.has(k.text) && toks[i + 1]?.text === "(" && toks[i + 1].t === "p") {
			for (const lit of argumentLiterals(toks, i + 2)) flag(lit);
		}
		// name: value, in an argument list (after `(` or `,`), never a ternary branch (`a ? label : 'x'`).
		if (k.t === "id" && NAMES.has(k.text) && toks[i + 1]?.text === ":" && toks[i + 1].t === "p" && toks[i + 2]?.text !== ":" && ["(", ","].includes(toks[i - 1]?.text ?? "")) {
			for (const lit of argumentLiterals(toks, i + 2)) flag(lit);
		}
		// Any other literal that reads as prose (`return 'Today, $date'`, a switch arm, a const table), unless a developer
		// or a machine reads it: a directive, a map key or index, a comparison, an error or log call.
		if (k.t === "str" && PROSE.test(k.text)) {
			const prev = toks[i - 1];
			const next = toks[i + 1];
			if (prev?.t === "id" && ["import", "export", "part", "library", "case"].includes(prev.text)) continue;
			if (next?.text === ":" && next.t === "p") continue;
			if (prev?.text === "[" || (next?.text === "]" && next.t === "p")) continue;
			if (prev?.t === "p" && ["=", "!"].includes(prev.text) && toks[i - 2]?.t === "p" && ["=", "!"].includes(toks[i - 2].text)) continue;
			if (next?.t === "p" && ["=", "!"].includes(next.text) && toks[i + 2]?.text === "=") continue;
			const call = enclosingCall(toks, i);
			if (call && DEV_CALLS.has(call)) continue;
			if (prev?.t === "id" && prev.text === "throw") continue;
			flag(k);
		}
	}
	return out.sort((a, b) => a.line - b.line);
}

/** Every `.dart` file under `dirs` (repo-relative): its violations, files with none omitted. */
export function scanDart(root: string, dirs: string[] = [DART_DIR]): Found {
	const found: Found = new Map();
	for (const dir of dirs) {
		for (const path of walk(`${root}/${dir}`, (p) => p.endsWith(".dart"))) {
			const file = rel(root, path);
			if (SKIPPED.some((s) => file.startsWith(s))) continue;
			const v = scanDartSource(readText(path));
			if (v.length) found.set(file, v);
		}
	}
	return found;
}
