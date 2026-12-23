// Code the guard cannot run but can read: the `-c` / `-e` string of `python`, `node`, `perl`, `ruby`, and the cells of omp's
// `eval` tool. It is not an interpreter. It reads the string literals and decides three things:
//   1. a literal that parses as a command of a guarded program ("git push origin main", `rm -rf /x`) is decided as bash;
//   2. adjacent literals ("git", "-C", "/x", "clean") are an argv and decided as a command;
//   3. a literal that names a path in a call that deletes, moves or writes (rmtree, rmSync, unlink, open(p, 'w'),
//      writeFile, Path(p).write_text…) is decided like the same path in `rm` or `>`.
// Interpolations (`{x}`, `${x}`, `#{x}`) are read as shell variables: unknown, as in bash.
import type { Verdict } from "./verdict";

export type Lang = "py" | "js" | "perl" | "ruby";

export interface InlineHooks {
	/** A string literal that may be a command line. */
	shell(text: string): Verdict | undefined;
	/** Adjacent string literals: an argv. */
	words(words: string[]): Verdict | undefined;
	/** A path the code writes. */
	write(path: string): Verdict | undefined;
	/** A path the code deletes or moves. */
	del(path: string): Verdict | undefined;
}

interface Lit {
	text: string;
	start: number;
	end: number;
}

/** The balanced `{…}` starting at `open` (a `{`), as the index after its `}`. */
function skipBraces(code: string, open: number): number {
	let depth = 0;
	for (let i = open; i < code.length; i++) {
		if (code[i] === "{") depth++;
		else if (code[i] === "}" && --depth === 0) return i + 1;
	}
	return code.length;
}

function scan(code: string, lang: Lang): Lit[] {
	const lits: Lit[] = [];
	for (let i = 0; i < code.length; ) {
		const c = code[i];
		if (lang !== "js" && c === "#") {
			while (i < code.length && code[i] !== "\n") i++;
		} else if (lang === "js" && c === "/" && code[i + 1] === "/") {
			while (i < code.length && code[i] !== "\n") i++;
		} else if (lang === "js" && c === "/" && code[i + 1] === "*") {
			const close = code.indexOf("*/", i + 2);
			i = close < 0 ? code.length : close + 2;
		} else if (c === '"' || c === "'" || c === "`") {
			const prefix = lang === "py" ? (/(?:^|\W)([rRbBuUfF]{1,2})$/.exec(code.slice(Math.max(0, i - 3), i))?.[1] ?? "") : "";
			const raw = /[rR]/.test(prefix);
			const fstring = /[fF]/.test(prefix);
			const quote = lang === "py" && c !== "`" && code.startsWith(c.repeat(3), i) ? c.repeat(3) : c;
			let text = "";
			let j = i + quote.length;
			for (; j < code.length && !code.startsWith(quote, j); ) {
				const d = code[j];
				if (d === "\\" && j + 1 < code.length) {
					const n = code[j + 1];
					text += raw ? d + n : n === "n" ? "\n" : n === "t" ? "\t" : n;
					j += 2;
				} else if (c === "`" && d === "$" && code[j + 1] === "{") {
					text += "$V";
					j = skipBraces(code, j + 1);
				} else if (fstring && d === "{") {
					if (code[j + 1] === "{") {
						text += "{";
						j += 2;
					} else {
						text += "$V";
						j = skipBraces(code, j);
					}
				} else if (lang === "ruby" && c === '"' && d === "#" && code[j + 1] === "{") {
					text += "$V";
					j = skipBraces(code, j + 1);
				} else {
					text += d;
					j++;
				}
			}
			const end = Math.min(code.length, j + quote.length);
			lits.push({ text, start: i, end });
			i = end;
		} else i++;
	}
	return lits;
}

const PATHLIKE = /^(?:\/|~|\.\.?\/|[A-Za-z]:[\\/])|^[^\s:*?"'<>|]+\/\S*$/;
const URL = /^[a-z][a-z0-9+.-]*:\/\//i;
const pathlike = (s: string) => PATHLIKE.test(s) && !URL.test(s);

type Kind = "del" | "write" | "copy" | "open";
const CALLS: Record<string, Kind> = {
	rmtree: "del", remove_tree: "del", rmSync: "del", rmdirSync: "del", unlinkSync: "del", unlink: "del", rmdir: "del", removedirs: "del", remove: "del",
	removeSync: "del", rename: "del", renameSync: "del", rm_rf: "del", rm_r: "del", rm_f: "del", rm: "del", mv: "del", move: "del", trash: "del", truncate: "del",
	send2trash: "del", chmod: "del", chown: "del", chmodSync: "del", chownSync: "del", shred: "del",
	writeFile: "write", writeFileSync: "write", appendFile: "write", appendFileSync: "write", write: "write", write_text: "write", write_bytes: "write",
	mkdir: "write", mkdirSync: "write", makedirs: "write", touch: "write", createWriteStream: "write",
	copyFile: "copy", copyFileSync: "copy", cp: "copy", cpSync: "copy", copy: "copy", copy2: "copy", copyfile: "copy", copytree: "copy",
	symlink: "copy", symlinkSync: "copy", link: "copy",
	open: "open", openSync: "open",
};
/** Methods of `pathlib.Path`: the path is in the `Path(...)` the call hangs off. */
const PATH_METHODS: Record<string, Kind> = { write_text: "write", write_bytes: "write", touch: "write", mkdir: "write", unlink: "del", rmdir: "del", rename: "del", replace: "del", open: "open" };
const CALL = new RegExp(`(?<![\\w$])(${[...Object.keys(CALLS), "replace"].join("|")})(?![\\w$])\\s*(\\()?`, "g");
const WRITE_MODE = /^(?:[wax][bt+]*|r[bt]*\+[bt]*)$/;
const SHELL_CALL = /(?:\b(?:sh|system|exec\w*|spawn\w*|run|call|check_output|check_call|popen|Popen)\s*\(?\s*|\$)[rRbBuUfF]{0,2}$/;

export function inlineVerdict(code: string, lang: Lang, hooks: InlineHooks): Verdict | undefined {
	const lits = scan(code, lang);
	const byStart = new Map(lits.map((l) => [l.start, l]));
	const inLit = (i: number) => lits.some((l) => i > l.start && i < l.end);

	// 1. command lines. A multi-line literal is data (a document being written) unless it is handed to a shell call.
	for (const l of lits) {
		if (!l.text.trim()) continue;
		if (l.text.includes("\n") && !SHELL_CALL.test(code.slice(Math.max(0, l.start - 40), l.start))) continue;
		const v = hooks.shell(l.text);
		if (v) return v;
	}
	// 2. argv runs: "git", "-C", "/x", "clean"
	for (let k = 0; k < lits.length; ) {
		let e = k;
		while (e + 1 < lits.length && /^\s*,\s*$/.test(code.slice(lits[e].end, lits[e + 1].start))) e++;
		if (e > k) {
			const v = hooks.words(lits.slice(k, e + 1).map((l) => l.text));
			if (v) return v;
		}
		k = e + 1;
	}
	// 3. calls that delete, move or write a literal path
	const extent = (open: number): number => {
		let depth = 0;
		for (let i = open; i < code.length; i++) {
			const l = byStart.get(i);
			if (l) i = l.end - 1;
			else if (code[i] === "(") depth++;
			else if (code[i] === ")" && --depth === 0) return i + 1;
		}
		return code.length;
	};
	const argsOf = (open: number, paren: boolean): Lit[] => {
		const end = paren ? extent(open) : (code.indexOf("\n", open) < 0 ? code.length : code.indexOf("\n", open));
		return lits.filter((l) => l.start >= open && l.end <= end);
	};
	for (const m of code.matchAll(CALL)) {
		const idx = m.index ?? 0;
		if (inLit(idx)) continue;
		const name = m[1];
		const paren = m[2] === "(";
		const open = idx + m[0].length - (paren ? 1 : 0);
		const args = argsOf(open, paren);
		let kind: Kind | undefined = CALLS[name];
		let paths = args.map((l) => l.text);
		const method = code[idx - 1] === ".";
		// `stream.write(text)` and `p.write_text(text)` take content, not a path (`Bun.write(path, data)` does take one).
		if (method && (name === "write_text" || name === "write_bytes" || (name === "write" && code.slice(idx - 4, idx) !== "Bun."))) kind = undefined;
		const viaPath = Object.hasOwn(PATH_METHODS, name) && method;
		if (viaPath) {
			// `Path("/x").write_text(…)`: the path is in the constructor call earlier on the same line.
			const from = code.lastIndexOf("Path(", idx);
			if (from >= code.lastIndexOf("\n", idx) + 1) {
				kind = PATH_METHODS[name];
				paths = argsOf(from + 4, true).map((l) => l.text);
			}
		}
		if (kind === undefined) continue;
		if (kind === "open" && !args.some((l) => WRITE_MODE.test(l.text))) continue;
		const named = paths.filter(pathlike);
		const targets = kind === "copy" ? named.slice(-1) : kind === "del" ? named : named.slice(0, 1);
		for (const p of targets) {
			const v = kind === "del" ? hooks.del(p) : hooks.write(p);
			if (v) return v;
		}
	}
	return undefined;
}
