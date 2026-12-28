/**
 * Owns: what a held call is about to do, named only from what the call really holds (a push, a file change, a deletion,
 * a web address, a plan). Anything else is its command or input as it is. Pure.
 */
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
	| { kind: "plan"; text: string }
	| { kind: "other"; tool: string; detail: string };

type Raw = Record<string, unknown>;
const str = (v: unknown) => (typeof v === "string" && v ? v : undefined);

/** A command built from several, or one whose words are only known when it runs: never summed up. */
const BUILT = /[;&|<>`$(){}#\n\r\\]/;
/** Whole words apart from each other: no quote left open and none glued to a word. */
const PLAIN = /^(?:(?:"[^"]*"|'[^']*'|[^\s"']+)(?:\s+|$))*$/;
const WORD = /"[^"]*"|'[^']*'|[^\s"']+/g;

/** The words of a single plain command, quotes removed; `undefined` for anything else. */
function words(command: string): string[] | undefined {
	const line = command.trim();
	if (BUILT.test(line) || !PLAIN.test(line)) return undefined;
	return (line.match(WORD) ?? []).map((w) => w.replace(/^(["'])(.*)\1$/, "$2"));
}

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
	const w = words(command);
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
				.replace(/\n$/, "")
				.split("\n")
				.map((l) => `${mark} ${l}`)
		: [];

/** A unified diff's lines, its headers left out. */
const unified = (diff: string) =>
	diff
		.replace(/\n$/, "")
		.split("\n")
		.filter((l) => !/^(\+\+\+|---|diff |index |@@)/.test(l))
		.map((l) => (/^[+-]/.test(l) ? `${l[0]} ${l.slice(1)}` : `  ${l.slice(1)}`));

const replaced = (e: Raw) => [
	...marked(e.old_string ?? e.old_text ?? e.oldText, "-"),
	...marked(e.new_string ?? e.new_text ?? e.newText, "+"),
];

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
	const full = str(input.file_path) ?? str(input.path) ?? str(input.notebook_path) ?? str(input.filePath);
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
	const url = category === "web" ? str(input.url) : undefined;
	if (url && URL.canParse(url) && new URL(url).host) return { kind: "web", url, host: new URL(url).host };
	const detail =
		str(input.command) ??
		str(input.query) ??
		str(input.pattern) ??
		(Object.keys(input).length ? JSON.stringify(input, null, 2) : (call.title ?? ""));
	return { kind: "other", tool: call.tool, detail };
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
