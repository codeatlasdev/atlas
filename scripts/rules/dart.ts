// ast-grep has no Dart grammar: the two structural rules that cover the phone app, on the tokenizer the i18n ratchet
// already uses (strings and comments are whole tokens, so braces and brackets inside them never count).
import { type Tok, tokenize } from "../i18n/hardcoded/dart.ts";

const AGENT = /^(omp|claude|codex|opencode)$/;
const CONTROL = new Set(["if", "for", "while", "switch", "catch"]);

/** The index of the bracket that opens what closes at `i`, or -1. */
function opener(toks: Tok[], i: number, open: string, close: string): number {
	for (let depth = 0; i >= 0; i--) {
		if (toks[i]!.text === close) depth++;
		else if (toks[i]!.text === open && --depth === 0) return i;
	}
	return -1;
}

const lineAt = (source: string, i: number) => source.slice(0, i).split("\n").length;

/** Named functions and methods with a block body: name and line count, signature to closing brace. */
export function functions(source: string, toks: Tok[] = tokenize(source)): { name: string; line: number; lines: number }[] {
	const out: { name: string; line: number; lines: number }[] = [];
	const open: ({ name: string; line: number } | undefined)[] = [];
	for (let i = 0; i < toks.length; i++) {
		const t = toks[i]!;
		if (t.t !== "p") continue;
		if (t.text === "{") {
			let j = i - 1;
			while (["async", "sync", "*"].includes(toks[j]?.text ?? "")) j--;
			let name: Tok | undefined;
			if (toks[j]?.text === ")") {
				let k = opener(toks, j, "(", ")") - 1;
				if (toks[k]?.text === ">") k = opener(toks, k, "<", ">") - 1;
				if (toks[k]?.t === "id" && !CONTROL.has(toks[k]!.text)) name = toks[k];
			}
			open.push(name && { name: name.text, line: lineAt(source, name.start) });
		} else if (t.text === "}") {
			const f = open.pop();
			if (f) out.push({ ...f, lines: lineAt(source, t.start) - f.line + 1 });
		}
	}
	return out;
}

/** Lines where a `[...]` literal holds two built-in agent ids side by side. */
export function agentLists(source: string, toks: Tok[] = tokenize(source)): number[] {
	const out: number[] = [];
	const id = (t: Tok | undefined) => t?.t === "str" && AGENT.test(t.text);
	for (let i = 0; i + 2 < toks.length; i++) {
		if (id(toks[i]) && toks[i + 1]!.text === "," && id(toks[i + 2])) {
			out.push(lineAt(source, toks[i]!.start));
			while (i + 2 < toks.length && toks[i + 1]!.text === "," && id(toks[i + 2])) i += 2;
		}
	}
	return out;
}
