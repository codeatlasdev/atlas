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

/**
 * What an engine does with its own agents and jobs through its file and wait tools (omp: `agent://`, `proc://`,
 * `wait`): no file is touched, and the words say what was.
 */
export interface Native {
	what: "agents" | "agent_read" | "agent_wrote" | "waited" | "jobs" | "job" | "job_stopped" | "job_wrote";
	name: string;
}

export function nativeOf(call: { tool: string; summary?: string }): Native | undefined {
	const tool = call.tool.toLowerCase();
	if (tool === "wait") return { what: "waited", name: "" };
	const [, scheme, path = ""] = /^(agent|history|proc):\/\/(\S*)/.exec(call.summary ?? "") ?? [];
	if (!scheme) return undefined;
	const wrote = tool === "write" || tool === "edit";
	if (!wrote && tool !== "read") return undefined;
	const name = path.split("?")[0]!.replace(/\/$/, "");
	if (scheme === "proc") {
		if (!name) return { what: "jobs", name };
		if (!wrote) return { what: "job", name };
		return name.endsWith("/kill")
			? { what: "job_stopped", name: name.slice(0, -5) }
			: { what: "job_wrote", name };
	}
	if (!name) return { what: "agents", name };
	return { what: wrote ? "agent_wrote" : "agent_read", name };
}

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
