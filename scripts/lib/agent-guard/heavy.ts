// The commands a project declares heavy (`heavy: true` on an action of its atlas.yaml), run directly by an agent: the
// answer is the same command through the machine queue. The same rules as `atlas hook` and `atlas heavy check`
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

/** The words of a simple command without what only runs it; `undefined` when it already names its slot. */
function bare(words: readonly string[]): string[] | undefined {
	let i = 0;
	const skipFlags = (withValue: RegExp) => {
		while (words[i]?.startsWith("-")) i += withValue.test(words[i]!) ? 2 : 1;
	};
	for (;;) {
		const w = words[i];
		if (w === undefined) break;
		if (w.startsWith("ATLAS_HEAVY_JOB=")) return undefined;
		if (/^[A-Za-z_]\w*=/.test(w) || ["nohup", "time", "command", "exec", "then", "do", "else", "!", "{"].includes(w)) i++;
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
		} else break;
	}
	return words.slice(i);
}

const same = (a: readonly string[], b: readonly string[]) => a.length === b.length && a.every((w, i) => w === b[i]);

/** `run`'s commands appear one after the other from `at`, the last one possibly with more arguments. */
function runsAt(line: readonly string[][], at: number, run: readonly string[][]): boolean {
	return run.every((want, j) => {
		const got = line[at + j];
		return !!got && same(j === run.length - 1 ? got.slice(0, want.length) : got, want);
	});
}

const quote = (arg: string) => (/^[A-Za-z0-9\-_./:=@%+,]+$/.test(arg) ? arg : `'${arg.replaceAll("'", `'\\''`)}'`);

/** `command` as `atlas run` takes it: its words as they are, or one quoted shell line when a shell has to read it. */
function argument(command: string): string {
	const words = /^[A-Za-z0-9\-_./:=@%+, ]+$/.test(command) && !/^\S*=/.test(command);
	return words ? command : quote(command);
}

/** The command through the queue for `command` run in `dir`, or `undefined` when nothing in it is declared heavy. */
export function queuedForm(command: string, dir: string): string | undefined {
	const line = parseShell(command).map((s) => bare(s.words));
	if (line.includes(undefined)) return undefined;
	const words = line as string[][];
	let at = dir;
	for (let i = 0; i < words.length; i++) {
		for (const h of declared(at)) {
			const run = parseShell(h.command).map((s) => bare(s.words) ?? []);
			if (run.length && run.every((s) => s.length) && runsAt(words, i, run)) return `atlas run --heavy --label ${quote(h.label)} -- ${argument(command.trim())}`;
		}
		if (words[i]![0] === "cd" && words[i]![1]) at = resolve(at, words[i]![1]!);
	}
	return undefined;
}
