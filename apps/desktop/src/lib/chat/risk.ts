/**
 * Owns: what in a command line cannot be taken back or reaches outside, wherever in the line it stands, so that a chain
 * of five commands does not look as harmless as its first. It warns, it never clears: a line it finds nothing in may
 * still do anything. Pure.
 */
import { shellWords } from "./shell.ts";

export type Risk = "force" | "delete" | "discard" | "download" | "admin" | "push";

/** The commands of a line: cut at what chains them, outside quotes. */
function parts(line: string): { text: string; piped: boolean }[] {
	const out: { text: string; piped: boolean }[] = [];
	let quote = "";
	let text = "";
	let piped = false;
	for (let i = 0; i < line.length; i++) {
		const c = line[i]!;
		if (c === "\\" && quote !== "'") {
			text += c + (line[++i] ?? "");
			continue;
		}
		if (quote) {
			if (c === quote) quote = "";
		} else if (c === "'" || c === '"') quote = c;
		// A group or a substitution holds commands too.
		else if (";&|\n(){}`".includes(c)) {
			if (text.trim()) out.push({ text, piped });
			piped = c === "|" && line[i - 1] !== "|" && line[i + 1] !== "|";
			text = "";
			continue;
		}
		text += c;
	}
	if (text.trim()) out.push({ text, piped });
	return out;
}

const SHELLS = new Set(["sh", "bash", "zsh", "fish", "python", "python3", "node", "perl", "ruby"]);
const GIT_VALUE = new Set(["-C", "-c", "--git-dir", "--work-tree"]);

function ofWords(words: string[], piped: boolean, fetched: boolean): Risk[] {
	const out: Risk[] = [];
	const w = [...words];
	while (w[0] && /^(\w+=.*|env|command|exec|nohup|time|then|do|else|xargs)$/.test(w[0])) w.shift();
	if (w[0] === "sudo" || w[0] === "doas") {
		out.push("admin");
		w.shift();
		while (w[0]?.startsWith("-")) w.shift();
	}
	const name = w.shift()?.split("/").at(-1);
	const has = (flag: RegExp) => w.some((a) => flag.test(a));
	if (name === "rm" || name === "rmdir" || name === "shred") out.push("delete");
	if (name === "find" && w.some((a, i) => a === "-delete" || (a === "-exec" && w[i + 1] === "rm")))
		out.push("delete");
	if (name && SHELLS.has(name) && piped && fetched) out.push("download");
	if (name === "git") {
		while (w[0]?.startsWith("-")) w.splice(0, GIT_VALUE.has(w[0]) ? 2 : 1);
		const act = w.shift();
		if (act === "push") {
			out.push("push");
			if (
				has(/^(-[a-z]*f[a-z]*|--force|--force-with-lease(=.*)?|--mirror)$/) ||
				w.some((a) => a.startsWith("+"))
			)
				out.push("force");
			if (has(/^(-d|--delete)$/) || w.some((a) => /^:./.test(a))) out.push("delete");
		}
		if (
			(act === "reset" && has(/^--hard$/)) ||
			(act === "clean" && has(/^(-[a-zA-Z]*f[a-zA-Z]*|--force)$/)) ||
			(act === "checkout" && has(/^(--|\.|-f|--force)$/)) ||
			(act === "restore" && !has(/^--staged$/)) ||
			(act === "stash" && has(/^(drop|clear)$/))
		)
			out.push("discard");
	}
	return out;
}

/** The gravest first. */
const ORDER: Risk[] = ["force", "delete", "discard", "download", "admin", "push"];

export function risksOf(command: string): Risk[] {
	const found = new Set<Risk>();
	let fetched = false;
	for (const { text, piped } of parts(command)) {
		// Words that expand are still words: what stands first says what runs.
		const words = shellWords(text.trim()) ?? text.trim().split(/\s+/);
		for (const risk of ofWords(words, piped, fetched)) found.add(risk);
		fetched = /^(curl|wget)$/.test(words[0]?.split("/").at(-1) ?? "") || (piped && fetched);
	}
	return ORDER.filter((r) => found.has(r));
}

/** What is asked about with its warning in sight, never from a list. */
export const grave = (command: string) => risksOf(command).some((r) => r !== "push");
