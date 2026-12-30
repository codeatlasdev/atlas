/**
 * The states the runner derives from one happy scene. Pure: what the fake backend answers instead (`transform`), which
 * commands destroy something (`destructive`) and what a run of animation frames says (`judgeFrames`).
 */

/** `pt-BR`, `pseudo` and `narrow` answer like `happy`; they change the language and (`narrow`, in pt-BR) the width. */
export const STATES = [
	"happy",
	"empty",
	"never",
	"late",
	"reject",
	"duplicate",
	"long",
	"pt-BR",
	"pseudo",
	"narrow",
] as const;
export type State = (typeof STATES)[number];

/** The window a state is seen in. */
export const WIDE = { width: 1280, height: 800 };
export const NARROW = { width: 700, height: 620 };

/** Keys whose strings are words or paths a person reads, so a very long one is still legal data. */
const TEXT: Record<string, true> = Object.fromEntries(
	[
		"name",
		"path",
		"old_path",
		"title",
		"text",
		"message",
		"branch",
		"label",
		"description",
		"root",
		"header",
		"subject",
		"base",
		"kind_label",
	].map((k) => [k, true]),
);
/** A word of 45 letters, with nothing to break on, then a path that breaks only at its hyphens. */
const LONG = `incomprehensibilidadeextraordinariamentelonga ${"a-very-long-segment-".repeat(4)}`;

/** A string inside a list (a git ref, a log line) counts as text too. */
function walk(
	value: unknown,
	key: string,
	list: (a: unknown[]) => unknown[],
	text: (s: string) => string,
): unknown {
	if (typeof value === "string") return TEXT[key] ? text(value) : value;
	if (Array.isArray(value))
		return list(value).map((v) => walk(v, typeof v === "string" ? "text" : key, list, text));
	if (value === null || typeof value !== "object") return value;
	return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, walk(v, k, list, text)]));
}

/** What `state` makes of the happy answer. */
export function transform(state: State, value: unknown): unknown {
	if (state === "empty")
		return walk(
			value,
			"",
			() => [],
			(s) => s,
		);
	if (state === "duplicate")
		return walk(
			value,
			"",
			(a) => (a.length ? [a[0], ...a] : a),
			(s) => s,
		);
	if (state === "long")
		return walk(
			value,
			"",
			(a) => a,
			(s) => (s ? `${s} ${LONG}` : s),
		);
	return value;
}

/** Read from the command's name, so a new one is caught without a list to keep. */
const DESTROYS =
	/(^|[_.|])(remove|delete|discard|purge|trash|forget|revoke|uninstall|kill|destroy|clear)([_.]|$)/;
const DESTRUCTIVE_GIT = (args: string[]) =>
	args[0] === "clean" ||
	(args[0] === "reset" && args.includes("--hard")) ||
	(args[0] === "checkout" && args.includes("--")) ||
	(args[0] === "restore" && !args.includes("--staged")) ||
	(args[0] === "branch" && args.some((a) => a === "-D" || a === "-d")) ||
	(args[0] === "stash" && (args[1] === "drop" || args[1] === "clear"));

export function destructive(cmd: string, args: Record<string, unknown> = {}): boolean {
	if (cmd === "git_run") return DESTRUCTIVE_GIT((args.args as string[]) ?? []);
	if (cmd === "host_call") return DESTROYS.test(String(args.cmd));
	return DESTROYS.test(cmd);
}

export interface Frame {
	/** Is there anything to see or use in the scene? */
	content: boolean;
	/** Where each anchor (a heading, a button, a tab, a label) is. */
	anchors: Record<string, [number, number]>;
}

export interface FrameFinding {
	rule: "empty" | "moved";
	anchor?: string;
	detail: string;
}

/** After the first frame with content: a frame without any, or an anchor of that first frame somewhere else. */
export function judgeFrames(frames: Frame[]): FrameFinding[] {
	const first = frames.findIndex((f) => f.content);
	if (first < 0) return [];
	const out: FrameFinding[] = [];
	/** Where each anchor was first seen. */
	const at = { ...frames[first].anchors };
	const moved = new Set<string>();
	for (let i = first + 1; i < frames.length; i++) {
		if (!frames[i].content) {
			out.push({ rule: "empty", detail: `frame ${i} is empty after frame ${first} showed content` });
			break;
		}
		for (const [key, [x, y]] of Object.entries(frames[i].anchors)) {
			const from = (at[key] ??= [x, y]);
			if (moved.has(key) || (Math.abs(from[0] - x) <= 2 && Math.abs(from[1] - y) <= 2)) continue;
			moved.add(key);
			out.push({
				rule: "moved",
				anchor: key,
				detail: `moved from ${from.join(",")} to ${x},${y} in frame ${i} of ${frames.length}`,
			});
		}
	}
	return out;
}

/** A line of a file that may legally be there twice: a list item, or a directive of `go.mod`. */
const REPEATABLE = /^\s*(- |replace\s|require\s|exclude\s)/;

/** `transform` for the content of a file. */
export function lines(state: State, text: string): string {
	if (state === "empty") return "";
	if (state !== "duplicate") return text;
	return text.replace(/^.*\n/gm, (line) => (REPEATABLE.test(line) ? line + line : line));
}
