/** Owns: what kind of work a tool call is, from the names every engine uses (claude, codex, opencode, omp). Pure. */

export type Category = "read" | "edit" | "run" | "search" | "web" | "other";

const BY_NAME: Record<string, Category> = {
	read: "read",
	notebookread: "read",
	cat: "read",
	view: "read",
	edit: "edit",
	multiedit: "edit",
	write: "edit",
	notebookedit: "edit",
	apply_patch: "edit",
	patch: "edit",
	file_change: "edit",
	bash: "run",
	shell: "run",
	exec: "run",
	command: "run",
	local_shell: "run",
	grep: "search",
	glob: "search",
	search: "search",
	list: "search",
	ls: "search",
	webfetch: "web",
	websearch: "web",
	web_fetch: "web",
	web_search: "web",
	fetch: "web",
};

/** hostd's verbs (run events), which win over a guess from the tool's name. */
const BY_VERB: Record<string, Category> = {
	read: "read",
	edit: "edit",
	write: "edit",
	run: "run",
	search: "search",
	fetch: "web",
	browse: "web",
};

export const categoryOf = (tool: string, verb?: string): Category =>
	BY_VERB[verb ?? ""] ?? BY_NAME[tool.toLowerCase()] ?? "other";

/** The engines' plan tools: the checklist in the turn is what they fill, so their calls are not a step. */
export const isPlanTool = (tool: string) => ["todowrite", "update_plan", "todo"].includes(tool.toLowerCase());

/** A tool's own name for a person: the last segment of an MCP id (`mcp__linear__get_issue` is `get_issue`). */
export const toolName = (tool: string) => tool.split("__").pop()!;

const linesOf = (v: unknown): string[] =>
	typeof v === "string" && v ? v.replace(/\n$/, "").split("\n") : [];

/**
 * Edit previews and command or search lines: only what an event carried (amendment 2 §G). A command's last six; an
 * edit's changed lines, eight at most, without those it leaves as they were around them.
 */
export function previewOf(call: {
	tool: string;
	peek?: string[];
	input?: Record<string, unknown>;
}): string[] {
	if (call.peek?.length) return call.peek.slice(-6);
	if (categoryOf(call.tool) !== "edit" || !call.input) return [];
	const { old_string, new_string, content } = call.input;
	const old = linesOf(old_string);
	const next = linesOf(new_string ?? content);
	let head = 0;
	while (head < old.length && head < next.length && old[head] === next[head]) head++;
	let tail = 0;
	while (tail < old.length - head && tail < next.length - head && old.at(-1 - tail) === next.at(-1 - tail))
		tail++;
	const went = old.slice(head, old.length - tail);
	const came = next.slice(head, next.length - tail);
	const kept = Math.min(went.length, Math.max(4, 8 - came.length));
	return [...went.slice(0, kept).map((l) => `- ${l}`), ...came.slice(0, 8 - kept).map((l) => `+ ${l}`)];
}

/** The fields of a call's input that say it on their own, best first. */
const SAYS = ["command", "file_path", "path", "notebook_path", "url", "pattern", "query"];

/** What a held call was asked to do, for a person: the command or its object; the JSON only when nothing says it. */
export function readableInput(input: unknown): string {
	const held = (input ?? {}) as Record<string, unknown>;
	const key = SAYS.find((k) => typeof held[k] === "string" && held[k]);
	return key ? (held[key] as string) : JSON.stringify(input, null, 2);
}
