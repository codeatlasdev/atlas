// Each harness describes a tool call in its own JSON; these turn them into the guard's `Call`, or `undefined` for a tool
// the guard has no opinion on (reads, searches, MCP tools that do not merge…).
import { fileURLToPath } from "node:url";
import { type Call, mergingTool } from "./decide";

const str = (v: unknown): string | undefined => (typeof v === "string" && v !== "" ? v : undefined);
const shellWord = (w: string) => (/^[\w@%+=:,./~-]+$/.test(w) ? w : `'${w.replaceAll("'", "'\\''")}'`);
const obj = (v: unknown): Record<string, unknown> => (v && typeof v === "object" ? (v as Record<string, unknown>) : {});

/** `*** Add|Update|Delete File: p` and `*** Move to: p` lines of a Codex `apply_patch` body. */
function patchPaths(patch: string): string[] {
	return [...patch.matchAll(/^\*\*\* (?:Add File|Update File|Delete File|Move to): (.+)$/gm)].map((m) => m[1].trim());
}

/** How omp's `edit`, `write`, `ast_edit` and `lsp` read a path argument (`expandPath` in its tools/path-utils.ts). */
function ompPath(raw: string): string | undefined {
	const p = raw.replace(/^:(?=[/\\~]|\.\.?[/\\]|[A-Za-z]:)/, "").replace(/^@(?=\/|~$|~\/)/, "");
	if (/^file:\/\//i.test(p)) return fileURLToPath(p);
	return /^[a-z][a-z0-9+.-]+:\/\//i.test(p) ? undefined : p; // `local://…`, `ssh://…`: not a file of a checkout
}

/** A sloppy `@@:open` header's path as omp reads it: JSON-quoted or bare; `undefined` when there is none to read. */
function headerPath(rest: string): string | undefined {
	const p = rest.trim();
	if (/(?:^|\s)all$/i.test(p)) return undefined;
	if (!p.startsWith('"')) return p || undefined;
	try {
		return str(JSON.parse(p));
	} catch {
		return undefined;
	}
}

/**
 * The files named inside an `edit` call's `input`, by the dialect omp detects (packages/utils/src/edit-input-paths.ts):
 * only the headers of that dialect count, so a body that quotes another dialect's header is text. `undefined`: at least
 * one file cannot be read.
 */
function editInputPaths(text: string): string[] | undefined {
	let found: (string | undefined)[];
	if (/^(?:[ \t]*\r?\n)*@@:open(?= |\r?\n|$)/.test(text)) {
		// A header starts at column zero; `\@@:open` is a literal row.
		found = [...text.matchAll(/^@@:open(?= |\r?$)([^\n]*)/gm)].map((m) => headerPath(m[1]));
	} else if (/^\s*(?:<<\S+\r?\n\s*)?(?:\*{3}[ \t]+Begin Patch\s+)?\*{3}[ \t]+(?:Edit|Add|Update|Delete)[ \t]+File:/i.test(text)) {
		found = [...text.matchAll(/^[ \t]*\*{3}[ \t]+(?:(?:Edit|Add|Update|Delete)[ \t]+File:|Move to:)([^\n]*)/gim)].map((m) => m[1].trim() || undefined);
	} else if (text.startsWith("# ")) {
		// `magic` mode: a `# path` line opens each file, unless it sits in a code fence.
		let fenced = false;
		found = [];
		for (const line of text.split("\n")) {
			if (line.startsWith("```")) fenced = !fenced;
			else if (!fenced && line.startsWith("# ")) found.push(line.slice(2).trim() || undefined);
		}
	} else {
		// Hashline: `[path#TAG]` sections, and `MV dest` inside one.
		found = [...text.matchAll(/^\[(.+?)#[0-9A-Fa-f]{4}\]/gm)].map((m) => m[1]);
		if (found.length) found.push(...[...text.matchAll(/^MV[ \t]+(.+?)[ \t\r]*$/gm)].map((m) => m[1].replace(/^"(.*)"$/, "$1")));
	}
	return found.length && found.every((p) => p !== undefined) ? (found as string[]) : undefined;
}

/** The files an `lsp` call changes: `rename` and `rename_file` apply unless told not to, `code_actions` only when told to. */
export function lspWrites(input: Record<string, unknown>): string[] {
	const { action, apply } = input;
	const renames = action === "rename" || action === "rename_file";
	if (!(renames ? apply !== false && apply !== "false" : action === "code_actions" && (apply === true || apply === "true"))) return [];
	const file = str(input.file);
	const paths = [file && file !== "*" ? file : "."];
	const to = action === "rename_file" ? str(input.new_name) : undefined;
	if (to) paths.push(to);
	return paths;
}

/** The files an `ast_edit` call rewrites (`paths`; omp also splits an entry on `;`). */
export function astEditWrites(input: Record<string, unknown>): string[] {
	return (Array.isArray(input.paths) ? input.paths : [input.paths, input.path]).flatMap((p) => str(p)?.split(";") ?? []).map((p) => p.trim()).filter(Boolean);
}

const writes = (paths: string[]): Call | undefined => {
	const files = paths.map(ompPath).filter((p): p is string => !!p);
	return paths.length ? { kind: "write", paths: files } : undefined;
};

/** MCP tools run in their own server: the guard only judges the ones that merge a pull request. */
const mcpMerge = (tool: unknown, input: unknown): Call | undefined =>
	typeof tool === "string" && tool.startsWith("mcp__") && mergingTool(tool, JSON.stringify(input ?? {})) ? { kind: "merge" } : undefined;

/**
 * PreToolUse payload of Claude Code (`Write`, `Edit`, `MultiEdit`, `NotebookEdit`, `Bash`, `PowerShell`, `Monitor`) and Codex
 * (`Bash`, `apply_patch`): `{ session_id, tool_name, tool_input, cwd }` on stdin (https://code.claude.com/docs/en/hooks,
 * "Common input fields"; https://developers.openai.com/codex/hooks, PreToolUse input: `session_id`, with a subagent's calls
 * carrying the parent's id).
 */
export function fromHook(payload: unknown): Call | undefined {
	const p = obj(payload);
	const input = obj(p.tool_input);
	switch (p.tool_name) {
		case "Write":
		case "Edit":
		case "MultiEdit":
		case "NotebookEdit": {
			const path = str(input.file_path) ?? str(input.notebook_path);
			return path ? { kind: "write", paths: [path] } : undefined;
		}
		case "apply_patch": {
			const patch = str(input.command);
			return patch ? { kind: "write", paths: patchPaths(patch) } : undefined;
		}
		case "Bash":
		case "PowerShell":
		case "Monitor": {
			const command = str(input.command);
			return command ? { kind: "bash", command } : undefined;
		}
		default:
			return mcpMerge(p.tool_name, input);
	}
}

/**
 * The agent session a hook payload belongs to (`session_id`, both Claude Code and Codex). A subagent's calls carry the
 * parent's: Codex says so (hooks, `session_id`: "Subagent hooks use the parent session id"), and Claude Code marks a
 * subagent with a separate `agent_id` and keeps its transcript under `<session_id>/subagents/` (hooks reference, "Common
 * input fields" and SubagentStop). So a session and its subagents own worktrees together, like omp's `rootSession`.
 */
export function hookSession(payload: unknown): string | undefined {
	return str(obj(payload).session_id);
}

/** omp `tool_call` event (`toolName`, `input`): https://github.com/can1357/oh-my-pi docs/hooks.md. */
export function fromOmp(event: unknown): Call | undefined {
	const e = obj(event);
	const input = obj(e.input);
	switch (e.toolName) {
		case "bash": {
			const command = str(input.command);
			return command ? { kind: "bash", command, cwd: str(input.cwd) } : undefined;
		}
		case "edit": {
			const named = [input.path, input.file_path, ...(Array.isArray(input.paths) ? input.paths : [])].map(str).filter((p): p is string => !!p);
			// `patch` mode renames through `edits[].rename`.
			if (Array.isArray(input.edits)) named.push(...input.edits.map((x) => str(obj(x).rename) ?? str(obj(x).path)).filter((p): p is string => !!p));
			const text = str(input.input);
			const inText = text ? editInputPaths(text) : undefined;
			// An edit whose files cannot be told is refused: allowing it let agents edit other checkouts.
			if ((text && !inText) || !(named.length || inText)) return { kind: "unreadable", tool: "edit" };
			return writes([...named, ...(inText ?? [])]);
		}
		case "write":
		case "notebook":
			return writes([input.path, input.file_path].map(str).filter((p): p is string => !!p));
		case "ast_edit":
			return writes(astEditWrites(input));
		case "lsp":
			return writes(lspWrites(input));
		case "eval": {
			const code = str(input.code);
			return code ? { kind: "eval", language: input.language === "py" ? "py" : "js", code } : undefined;
		}
		case "debug": {
			// Launching a program is running a command; the other actions drive a session that already exists.
			const program = str(input.program);
			if (input.action !== "launch" || !program) return undefined;
			const args = Array.isArray(input.args) ? input.args.filter((a): a is string => typeof a === "string") : [];
			return { kind: "bash", command: [program, ...args].map(shellWord).join(" "), cwd: str(input.cwd) };
		}
		case "github": {
			// `pr_push` is the one operation that pushes (the other write operations call `gh pr create|edit|ready|close`).
			if (input.op !== "pr_push") return undefined;
			const force = input.forceWithLease === true ? " --force-with-lease" : "";
			return { kind: "bash", command: `git push${force} origin ${shellWord(str(input.branch) ?? "HEAD")}` };
		}
		default:
			return mcpMerge(e.toolName, input);
	}
}
