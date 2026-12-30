// The commands a project declares heavy (`heavy: true` on an action of its atlas.yaml), run directly by an agent: the
// answer is the same command through the machine queue. The same rules as `atlas hook` and `atlas machine queue check`
// (crates/atlas-cli/src/commands/hook/heavy.rs), held together by testdata/heavy-command-cases.json.
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { parseShell } from "./shell";

interface Heavy {
	label: string;
	command: string;
}

/** The heavy actions of the nearest atlas.yaml at or above `dir`. A file that cannot be read declares nothing. */
function declared(dir: string): Heavy[] {
	for (let at = dir; ; at = dirname(at)) {
		const file = join(at, "atlas.yaml");
		if (existsSync(file)) {
			try {
				const actions = (Bun.YAML.parse(readFileSync(file, "utf8")) as { actions?: unknown }).actions;
				return Array.isArray(actions) ? actions.filter((a) => a?.heavy === true && typeof a.command === "string" && typeof a.label === "string") : [];
			} catch {
				return [];
			}
		}
		if (dirname(at) === at) return [];
	}
}

/** A slot's marker (`atlas run --heavy` sets it). Only the guard's own environment says there is a slot: a command that
 * sets it is refused, or it would be the way around the queue. */
const MARKER = "ATLAS_HEAVY_JOB";
/** Flags that only change what a run prints: a declared command with these after it is still that command. */
const OUTPUT_FLAGS = new Set(["--json", "--quiet", "--verbose", "--no-color"]);

/** A simple command without what only runs it, and whether that gave it the slot marker. */
function bare(words: readonly string[]): { words: string[]; marked: boolean } {
	let i = 0;
	let marked = false;
	const skipFlags = (withValue: RegExp) => {
		while (words[i]?.startsWith("-")) i += withValue.test(words[i]!) ? 2 : 1;
	};
	for (;;) {
		const w = words[i];
		if (w === undefined) break;
		if (/^[A-Za-z_]\w*=/.test(w)) {
			marked ||= w.startsWith(`${MARKER}=`);
			i++;
		} else if (["nohup", "time", "command", "exec", "then", "do", "else", "!", "{"].includes(w)) i++;
		else if (w === "env") {
			i++;
			skipFlags(/^-u$/);
		} else if (w === "nice") {
			i++;
			skipFlags(/^-n$/);
		} else if (w === "timeout") {
			i++;
			skipFlags(/^-[sk]$/);
			i++; // the duration
		} else if (w === "atlas" && words[i + 1] === "term" && words[i + 2] === "run" && words.indexOf("--", i) > 0) {
			// hostd starts it: it takes the machine as if typed here.
			i = words.indexOf("--", i) + 1;
		} else break;
	}
	const rest = words.slice(i);
	marked ||= ["export", "declare", "typeset", "readonly"].includes(rest[0] ?? "") && rest.some((w) => w === MARKER || w.startsWith(`${MARKER}=`));
	return { words: rest, marked };
}

/** Does the shell line give any command the slot marker, strings handed to another shell included? */
function marks(command: string, depth = 0): boolean {
	return parseShell(command).some((s) => {
		const { words, marked } = bare(s.words);
		if (marked) return true;
		const script = words[0] === "eval" ? words.slice(1).join(" ") : /(?:^|\/)(?:ba|z|da)?sh$/.test(words[0] ?? "") ? words[words.findIndex((w) => /^-[a-z]*c$/.test(w)) + 1] : undefined;
		return script !== undefined && depth < 3 && marks(script, depth + 1);
	});
}

const same = (a: readonly string[], b: readonly string[]) => a.length === b.length && a.every((w, i) => w === b[i]);

/** `run`'s commands, word for word, one after the other from `at`; only output flags may follow the last one. */
function runsAt(line: readonly string[][], at: number, run: readonly string[][]): boolean {
	return run.every((want, j) => {
		const got = line[at + j];
		if (!got || j < run.length - 1) return !!got && same(got, want);
		return same(got.slice(0, want.length), want) && got.slice(want.length).every((w) => OUTPUT_FLAGS.has(w));
	});
}

const quote = (arg: string) => (/^[A-Za-z0-9\-_./:=@%+,]+$/.test(arg) ? arg : `'${arg.replaceAll("'", `'\\''`)}'`);

/** `command` as `atlas run` takes it: its words as they are, or one quoted shell line when a shell has to read it. */
function argument(command: string): string {
	const words = /^[A-Za-z0-9\-_./:=@%+, ]+$/.test(command) && !/^\S*=/.test(command);
	return words ? command : quote(command);
}

/** The label of the declared command `command` runs from `dir`, if it runs one. */
function heavyLabel(command: string, dir: string): string | undefined {
	const line = parseShell(command).map((s) => bare(s.words).words);
	let at = dir;
	for (let i = 0; i < line.length; i++) {
		for (const h of declared(at)) {
			const run = parseShell(h.command).map((s) => bare(s.words).words);
			if (run.length && run.every((s) => s.length) && runsAt(line, i, run)) return h.label;
		}
		if (line[i]![0] === "cd" && line[i]![1]) at = resolve(at, line[i]![1]!);
	}
	return undefined;
}

/** A marker assignment as typed, with the `export`/`env` in front of it and the separator after it. */
const ASSIGNED = new RegExp(`(?:\\b(?:export|env|declare -x|typeset -x)\\s+)?\\b${MARKER}(?:=(?:"[^"]*"|'[^']*'|[^\\s;&|'"]*))?(?:[ \\t]*(?:;|&&|\\n))?[ \\t]*`, "g");

/** Why `command`, run in `dir` outside a job that holds a slot, goes through the queue first. */
export function heavyRefusal(command: string, dir: string): string | undefined {
	const marked = marks(command);
	const line = marked ? command.replace(ASSIGNED, "").trim() : command.trim();
	const label = heavyLabel(line, dir);
	if (!marked && label === undefined) return undefined;
	const why = marked ? `the command sets ${MARKER}, which only a job that holds a slot has` : "this is a heavy command of the project (heavy: true in atlas.yaml)";
	const named = label === undefined ? "" : ` --label ${quote(label)}`;
	return `refused: ${why}. Run it through the machine queue:\n  atlas run --heavy${named} -- ${line ? argument(line) : "<command>"}`;
}
