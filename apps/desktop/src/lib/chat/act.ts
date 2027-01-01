/**
 * Owns: what a held call is about to do, named only from what the call really holds (a push, a file read or changed, a
 * deletion, a web address, a plan). Anything else is its command or input as it is. Pure.
 */
import { shellWords } from "./shell.ts";
import { categoryOf } from "./tools.ts";

export interface Change {
	/** Relative to the conversation's folder when inside it. */
	path: string;
	full: string;
	op: "edit" | "write" | "delete";
	/** `- ` removed, `+ ` added, two spaces for context. */
	lines: string[];
	/** The edit replaces every occurrence, not the one shown. */
	every?: boolean;
}

export type Act =
	| { kind: "push"; command: string; remote?: string; branch?: string; force: boolean }
	| { kind: "delete"; command: string; paths: string[]; recursive: boolean }
	| { kind: "run"; command: string }
	| { kind: "files"; changes: Change[] }
	| { kind: "web"; host: string; url: string }
	| { kind: "read"; path: string; full: string }
	| { kind: "plan"; text: string }
	| { kind: "other"; tool: string; detail: string };

type Raw = Record<string, unknown>;
const str = (v: unknown) => (typeof v === "string" && v ? v : undefined);

const QUIET = new Set([
	"-u",
	"--set-upstream",
	"-v",
	"--verbose",
	"-q",
	"--quiet",
	"--no-verify",
	"--progress",
]);
const FORCE = /^(-f|--force|--force-with-lease(=.*)?)$/;

function push(command: string, args: string[]): Act | undefined {
	let force = false;
	const at: string[] = [];
	for (const a of args) {
		if (FORCE.test(a)) force = true;
		else if (!a.startsWith("-")) at.push(a);
		// Deleting, mirroring, every branch or tags: not "a push of a branch".
		else if (!QUIET.has(a)) return undefined;
	}
	const [remote, spec, more] = at;
	if (more !== undefined) return undefined;
	let branch: string | undefined;
	if (spec !== undefined) {
		if (spec.startsWith("+")) force = true;
		const [from, to, extra] = spec.replace(/^\+/, "").split(":");
		// `:name` deletes the remote branch.
		if (!from || extra !== undefined || to === "") return undefined;
		branch = to ?? (from === "HEAD" ? undefined : from);
	}
	return { kind: "push", command, force, ...(remote ? { remote } : {}), ...(branch ? { branch } : {}) };
}

function remove(command: string, args: string[]): Act | undefined {
	let recursive = false;
	const paths: string[] = [];
	for (const a of args) {
		if (/^(-[rRfvid]+|--recursive|--force|--verbose)$/.test(a)) recursive ||= /^-.*[rR]|--recursive/.test(a);
		else if (a.startsWith("-")) return undefined;
		else paths.push(a);
	}
	return paths.length ? { kind: "delete", command, paths, recursive } : undefined;
}

function shell(command: string): Act {
	const w = shellWords(command.trim());
	const named =
		w?.[0] === "git" && w[1] === "push"
			? push(command, w.slice(2))
			: w?.[0] === "rm"
				? remove(command, w.slice(1))
				: undefined;
	return named ?? { kind: "run", command };
}

const inside = (path: string, cwd: string) =>
	cwd && path.startsWith(`${cwd.replace(/[\\/]$/, "")}/`)
		? path.slice(cwd.replace(/[\\/]$/, "").length + 1)
		: path;

const marked = (text: unknown, mark: "+" | "-") =>
	str(text)
		? (text as string)
				.replace(/\r?\n$/, "")
				.split(/\r?\n/)
				.map((l) => `${mark} ${l}`)
		: [];

/** A unified diff's lines, its headers left out. */
const unified = (diff: string) =>
	diff
		.replace(/\r?\n$/, "")
		.split(/\r?\n/)
		.filter((l) => !/^(\+\+\+|---|diff |index |@@)/.test(l))
		.map((l) => (/^[+-]/.test(l) ? `${l[0]} ${l.slice(1)}` : `  ${l.slice(1)}`));

const replaced = (e: Raw) => [
	...marked(e.old_string ?? e.old_text ?? e.oldText, "-"),
	...marked(e.new_string ?? e.new_text ?? e.newText, "+"),
];

/** The one file a call is about, under the name each engine gives it. */
const PATH_KEYS = ["file_path", "path", "notebook_path", "filePath"];
const pathKey = (input: Raw) => PATH_KEYS.find((k) => str(input[k]));
const pathOf = (input: Raw) => str(input[pathKey(input) ?? ""]);

/** The files a call changes, when its input says which and how. */
function changes(tool: string, input: Raw, cwd: string): Change[] {
	// codex: one entry per file, each with its own diff.
	if (Array.isArray(input.changes))
		return (input.changes as Raw[]).flatMap((c) => {
			const full = str(c.path);
			if (!full) return [];
			const type = (c.kind as Raw | undefined)?.type;
			const diff = str(c.diff) ?? "";
			return [
				{
					full,
					path: inside(full, cwd),
					op: type === "delete" ? "delete" : type === "add" ? "write" : "edit",
					// A new file's "diff" may be its bare content.
					lines: type === "add" && !/^@@/m.test(diff) ? marked(diff, "+") : unified(diff),
				} satisfies Change,
			];
		});
	const full = pathOf(input);
	if (!full) return [];
	const edits = Array.isArray(input.edits) ? (input.edits as Raw[]) : [input];
	const lines = edits.flatMap(replaced);
	const content = str(input.content) ?? str(input.new_source);
	return [
		{
			full,
			path: inside(full, cwd),
			op: content && !lines.length ? "write" : "edit",
			lines: lines.length ? lines : marked(content, "+"),
			...(edits.some((e) => e.replace_all === true) ? { every: true } : {}),
		},
	];
}

export function actOf(call: {
	tool: string;
	input?: unknown;
	/** What the engine itself titled the card. */
	title?: string | undefined;
	/** The text of a plan the engine asks to carry out. */
	plan?: string | undefined;
	cwd?: string | undefined;
}): Act {
	const input = (call.input && typeof call.input === "object" ? call.input : {}) as Raw;
	const plan = call.plan ?? (call.tool === "ExitPlanMode" ? str(input.plan) : undefined);
	if (plan) return { kind: "plan", text: plan };
	const category = categoryOf(call.tool);
	if (category === "run") {
		const command = Array.isArray(input.command) ? input.command.join(" ") : str(input.command);
		if (command) return shell(command);
	}
	if (category === "edit") {
		const found = changes(call.tool, input, call.cwd ?? "");
		if (found.length) return { kind: "files", changes: found };
	}
	const file = category === "read" ? pathOf(input) : undefined;
	if (file) return { kind: "read", full: file, path: inside(file, call.cwd ?? "") };
	const url = category === "web" ? str(input.url) : undefined;
	if (url && URL.canParse(url) && new URL(url).host) return { kind: "web", url, host: new URL(url).host };
	const detail =
		str(input.command) ??
		str(input.query) ??
		str(input.pattern) ??
		(Object.keys(input).length ? JSON.stringify(input, null, 2) : (call.title ?? ""));
	return { kind: "other", tool: call.tool, detail };
}

const firstKey = (input: Raw, keys: readonly string[]) => keys.find((k) => input[k] != null);

/** The arguments the card draws for an act: exactly the ones `actOf` read, so that a second path is not one of them. */
function drawn(act: Act, input: Raw): (string | undefined)[] {
	if (act.kind === "files") {
		if (Array.isArray(input.changes)) return ["changes"];
		const path = pathKey(input);
		const edits = Array.isArray(input.edits);
		const old = edits ? "edits" : firstKey(input, ["old_string", "old_text", "oldText"]);
		const now = edits ? "edits" : firstKey(input, ["new_string", "new_text", "newText"]);
		const lines = (edits ? (input.edits as Raw[]) : [input]).some((e) => replaced(e).length);
		const whole = lines ? undefined : ["content", "new_source"].find((k) => str(input[k]));
		return [path, old, now, whole, "replace_all"];
	}
	if (act.kind === "web") return ["url"];
	if (act.kind === "read") return [pathKey(input)];
	if (act.kind === "plan") return ["plan", "planFilePath"];
	// The engine's own words about its command change nothing in what runs.
	if (act.kind !== "other") return ["command", "description"];
	return [["command", "query", "pattern"].find((k) => str(input[k]))];
}

/** The arguments of a call that its card does not draw, one `key: value` each: nothing is allowed unseen. */
export function besides(act: Act, given: unknown): string[] {
	if (!given || typeof given !== "object") return [];
	const input = given as Raw;
	const seen = drawn(act, input);
	// No argument of it is the text: the whole input is.
	if (act.kind === "other" && seen[0] === undefined) return [];
	const out = Object.entries(input)
		.filter(([k, v]) => v != null && !seen.includes(k))
		.map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`);
	// codex: a change may also move its file.
	if (act.kind === "files" && Array.isArray(input.changes))
		for (const c of input.changes as Raw[]) {
			const to = str((c.kind as Raw | undefined)?.move_path);
			if (to) out.push(`move_path: ${String(c.path)} -> ${to}`);
		}
	return out;
}

/** The most of one text a card shows before it is asked to show all: ten lines of a narrow card. */
const TEXT_LINES = 10;
const TEXT_CHARS = 600;

/** `text`, or its beginning when it is too long to be read where it stands. */
export function beginning(text: string): string {
	const lines = text.split("\n", TEXT_LINES + 1);
	const first = lines.length > TEXT_LINES ? lines.slice(0, TEXT_LINES).join("\n") : text;
	return first.slice(0, TEXT_CHARS);
}

/** What a rule of "for this session" lets through, read from the engine's own spelling of it. */
export type Allowed =
	| { kind: "exact"; command: string }
	| { kind: "prefix"; prefix: string }
	| { kind: "match"; tool: string; pattern: string }
	| { kind: "domain"; host: string }
	| { kind: "every"; tool: string };

export function allowedBy(rule: string): Allowed {
	const parts = /^([^(]+)\((.*)\)$/s.exec(rule);
	if (!parts) return { kind: "every", tool: rule };
	const [, tool, what] = parts as unknown as [string, string, string];
	if (what.startsWith("domain:")) return { kind: "domain", host: what.slice(7) };
	if (tool === "Bash") {
		if (what.endsWith(":*") && !what.slice(0, -2).includes("*"))
			return { kind: "prefix", prefix: what.slice(0, -2) };
		if (!what.includes("*")) return { kind: "exact", command: what };
	}
	return { kind: "match", tool, pattern: what };
}
