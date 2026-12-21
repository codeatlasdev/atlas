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

export type Tok = { t: "str"; start: number; end: number; text: string; inner?: Tok[] } | { t: "id"; start: number; end: number; text: string } | { t: "p"; start: number; end: number; text: string };

const IDENT = /[A-Za-z_$][A-Za-z0-9_$]*/y;
/** An identifier in `$name` interpolation: Dart ends it at the next `$`. */
const INTERPOLATED = /[A-Za-z_][A-Za-z0-9_]*/y;

/** End of the string literal that opens at `i` (a quote, or `r` + quote), and its literal text with interpolations cut out. */
function readString(src: string, i: number): { end: number; text: string; inner: [number, number][] } {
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
	const inner: [number, number][] = [];
	while (i < src.length && !src.startsWith(close, i)) {
		const c = src[i];
		if (!raw && c === "\\") {
			// `\u2212`, `\u{1f600}` and `\x1b` are one character that is not a letter; `\n` and `\t` are spacing.
			const code = /^(?:u\{[0-9a-fA-F]+\}|u[0-9a-fA-F]{4}|x[0-9a-fA-F]{2})/.exec(src.slice(i + 1, i + 12));
			text += code ? "\u0001" : src[i + 1] === "n" || src[i + 1] === "t" ? " " : src[i + 1];
			i += 1 + (code ? code[0].length : 1);
		} else if (!raw && c === "$" && src[i + 1] === "{") {
			const end = skipBraces(src, i + 1);
			inner.push([i + 2, end - 1]);
			i = end;
			text += "\u0000";
		} else if (!raw && c === "$" && /[A-Za-z_]/.test(src[i + 1] ?? "")) {
			INTERPOLATED.lastIndex = i + 1;
			i = INTERPOLATED.exec(src) ? INTERPOLATED.lastIndex : i + 1;
			text += "\u0000";
		} else if (!triple && c === "\n") {
			break; // unterminated: stop at the line end rather than swallowing the file
		} else {
			text += c;
			i++;
		}
	}
	return { end: Math.min(src.length, i + close.length), text, inner };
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

export function tokenize(src: string, from = 0, to = src.length): Tok[] {
	const out: Tok[] = [];
	let i = from;
	while (i < to) {
		const c = src[i];
		if (/\s/.test(c)) i++;
		else if (src.startsWith("//", i)) i = src.indexOf("\n", i) < 0 ? src.length : src.indexOf("\n", i);
		else if (src.startsWith("/*", i)) i = src.indexOf("*/", i) < 0 ? src.length : src.indexOf("*/", i) + 2;
		else if (c === "'" || c === '"' || ((c === "r") && (src[i + 1] === "'" || src[i + 1] === '"'))) {
			const s = readString(src, i);
			const inner = s.inner.flatMap(([a, b]) => tokenize(src, a, b));
			out.push({ t: "str", start: i, end: s.end, text: s.text, ...(inner.length ? { inner } : {}) });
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
			// The operand of a comparison (`s.state == 'signed_in' ? a : b`) is matched, not shown.
			const op = (a?: Tok, b?: Tok) => a?.t === "p" && b?.t === "p" && ["=", "!"].includes(a.text) === (b.text === "=") && (a.text === "=" || a.text === "!") && b.text === "=";
			if (op(toks[i - 2], toks[i - 1]) || op(toks[i + 1], toks[i + 2])) continue;
			out.push(k);
		}
	}
	return out;
}

/** Calls whose string argument is for a developer or a machine, never a person (a log, an error, a text search or a pattern). */
const DEV_CALLS = new Set(["ValueKey", "Key", "GlobalKey", "contains", "startsWith", "endsWith", "indexOf", "lastIndexOf", "split", "replaceAll", "replaceFirst", "hasMatch", "firstMatch", "allMatches", "containsKey", "RegExp", "debugPrint", "print", "log", "debugPrintStack", "assert", "ArgumentError", "StateError", "FormatException", "UnsupportedError", "Exception", "UnimplementedError", "RangeError", "AssertionError"]);

/** Words a person reads: a capitalised word, two words with a space between, or an interpolation followed by a word
 * (`$n tools`). An identifier, a path, a unit suffix (`${n}s`) or a protocol token (`per_subject`, `owner/repo`) is not prose. */
const PROSE = /^\s*\p{Lu}\p{Ll}|\p{L}+ \p{L}{2}|\u0000 [·\p{L}]|\p{L}{2,} \u0000/u;

/** A single lowercase word (`'working'`): prose only where the code makes it the value a person reads. */
const WORD = /^\p{Ll}+$/u;

/** Does the single word at token `i` sit where its value is shown: the result of a switch arm or an arrow (`A => 'idle'`), or
 * the value of a string map that is read as a lookup (`{'a': 'idle'}[k]`, `Map<String, String> x = {..}`, `<String, String>{..}`)?
 * A JSON body (`{'source': 'mobile'}` handed to a call) is neither: the protocol words stay unflagged. */
function singleWordIsShown(toks: Tok[], i: number): boolean {
	const prev = toks[i - 1];
	if (prev?.text === ">" && toks[i - 2]?.text === "=") return true;
	if (prev?.text !== ":" || toks[i - 2]?.t !== "str" || !["{", ","].includes(toks[i - 3]?.text ?? "")) return false;
	let depth = 0;
	let open = -1;
	for (let j = i - 1; j >= 0; j--) {
		const k = toks[j];
		if (k.t !== "p") continue;
		if (CLOSE.includes(k.text)) depth++;
		else if (OPEN.includes(k.text)) {
			if (depth === 0) {
				open = k.text === "{" ? j : -1;
				break;
			}
			depth--;
		}
	}
	if (open < 0) return false;
	let close = open + 1;
	for (depth = 1; close < toks.length && depth > 0; close++) {
		if (toks[close].t !== "p") continue;
		if (OPEN.includes(toks[close].text)) depth++;
		else if (CLOSE.includes(toks[close].text)) depth--;
	}
	if (toks[close]?.text === "[") return true;
	// `Map<K, String> name = {` / `const <K, String>{`: the map's value type is String.
	let b = open - 1;
	if (toks[b]?.text === "const") b--;
	if (toks[b]?.text === "=") b -= 2;
	return toks[b]?.text === ">" && toks[b - 1]?.text === "String" && toks[b - 2]?.text === ",";
}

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

/** The string literals of `source` a person reads (see the file header), in source order. */
export function flaggedLiterals(source: string, toks: Tok[] = tokenize(source)): Tok[] {
	const lines = source.split("\n");
	const out: Tok[] = [];
	const seen = new Set<number>();
	collect(source, lines, toks, false, out, seen);
	return out.sort((a, b) => a.start - b.start);
}

/** `loose`: the tokens are what sits inside a `${..}`, where a literal is the word of a ternary or a fallback
 * (`${n == 1 ? 'file' : 'files'}`): any word is prose there, not only a capitalised one or a pair. */
function collect(source: string, lines: string[], toks: Tok[], loose: boolean, out: Tok[], seen: Set<number>) {
	const flag = (lit: Tok) => {
		if (seen.has(lit.start) || lit.t !== "str" || !hasLetters(lit.text)) return;
		const line = lineOf(source, lit.start);
		if (/i18n-ignore/.test(lines[line - 1] ?? "") || /i18n-ignore/.test(lines[line - 2] ?? "")) return;
		seen.add(lit.start);
		out.push(lit);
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
		if (k.t === "str" && (loose ? /\p{L}{2}/u.test(k.text) : PROSE.test(k.text) || (WORD.test(k.text) && singleWordIsShown(toks, i)))) {
			const prev = toks[i - 1];
			const next = toks[i + 1];
			if (prev?.t === "id" && ["import", "export", "part", "library", "case"].includes(prev.text)) continue;
			// A font family is a name for the renderer.
			if (prev?.text === ":" && ["fontFamily", "package"].includes(toks[i - 2]?.text ?? "")) continue;
			// A map key (`{'a': 1}`, `, 'b': 2`) is data; the branch of a ternary (`x ? 'a' : 'b'`) is read.
			if (next?.text === ":" && next.t === "p" && (prev?.text === "{" || prev?.text === ",")) continue;
			// `m['Reviewer']` and `m["a" "b"]` index a map; `['Review', 'Open']` is a list of words and is read.
			if (prev?.text === "[" && (toks[i - 2]?.t === "id" && !["const", "return", "in", "yield", "await"].includes(toks[i - 2].text) || [")", "]"].includes(toks[i - 2]?.text ?? ""))) continue;
			if (prev?.t === "p" && ["=", "!"].includes(prev.text) && toks[i - 2]?.t === "p" && ["=", "!"].includes(toks[i - 2].text)) continue;
			if (next?.t === "p" && ["=", "!"].includes(next.text) && toks[i + 2]?.text === "=") continue;
			// A pattern of a switch (`'add' => ..`) is matched, not shown.
			if (next?.t === "p" && next.text === "=" && toks[i + 1] && toks[i + 2]?.text === ">") continue;
			const call = enclosingCall(toks, i);
			if (call && DEV_CALLS.has(call)) continue;
			// Inside a `${..}` only a word that is a branch of the expression is text; an argument of a call is data.
			if (loose && call) continue;
			if (prev?.t === "id" && prev.text === "throw") continue;
			flag(k);
		}
		if (k.t === "str" && k.inner) {
			const call = enclosingCall(toks, i);
			const dev = (call !== undefined && DEV_CALLS.has(call)) || (toks[i - 1]?.t === "id" && toks[i - 1].text === "throw");
			if (!dev) collect(source, lines, k.inner, true, out, seen);
		}
	}
}

export function scanDartSource(source: string): Violation[] {
	return flaggedLiterals(source).map((lit) => ({ line: lineOf(source, lit.start), text: lit.text.replaceAll("\u0000", "…").trim().replace(/\s+/g, " ").slice(0, 60) }));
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
