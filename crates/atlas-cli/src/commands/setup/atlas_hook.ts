// managed by atlas setup — atlas __ATLAS_VERSION__ — do not edit; `atlas setup omp --apply` rewrites this file
//
// OMP hook for Atlas projects (a directory tree containing atlas.yaml), installed by
// `atlas setup omp` as part of the ~/.atlas/omp-plugin plugin:
//   1. first agent turn of a session: inject `atlas dev status` (once per session)
//   2. tool_call guard: block commands (bash, or hub `start`) that would start the interactive `atlas dev` TUI, and a
//      command atlas.yaml declares heavy that is run outside the machine queue (`atlas machine queue check`)
//   3. tool_call agent guard: `atlas hook omp guard` decides what the call may do (other people's checkouts, shared
//      stash, force-push…), in any project. A directory with its own `.omp/extensions/agent-guard.ts` is left to it.
// Never throws, no network, every exec has a 2s timeout.

import { spawn, spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const CONFIG_FILE = "atlas.yaml";
const EXEC_TIMEOUT_MS = 2000;
const MAX_STATUS_LINES = 25;

// Minimal structural slice of OMP's ExtensionAPI / ExtensionContext used here.
interface SessionManager {
	getSessionId?: () => string;
	/** Read by the guard's `rootSession` to walk from a subagent to the session that spawned it. */
	getHeader?: () => unknown;
}
interface HookContext {
	cwd?: string;
	sessionManager?: SessionManager;
}
interface ExecResult {
	stdout?: string;
	code: number;
}
interface HookApi {
	exec(command: string, args: string[], options?: { cwd?: string; timeout?: number }): Promise<ExecResult>;
	on(event: "before_agent_start", handler: (event: unknown, ctx: HookContext) => Promise<unknown>): void;
	on(event: "tool_call" | "tool_result" | "session_stop", handler: (event: unknown, ctx: HookContext) => Promise<unknown>): void;
	sendMessage(message: { customType: string; content: string; display: boolean; attribution: string }, options: { deliverAs: "nextTurn" }): void;
}

function findRoot(start: string): string | undefined {
	let dir = start;
	for (let i = 0; i < 64; i++) {
		if (existsSync(join(dir, CONFIG_FILE))) return dir;
		const parent = dirname(dir);
		if (parent === dir) return undefined;
		dir = parent;
	}
	return undefined;
}

function devScriptIsAtlasDev(root: string): boolean {
	try {
		const pkg: unknown = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
		const dev = (pkg as { scripts?: { dev?: unknown } } | null)?.scripts?.dev;
		return /^\s*atlas\s+dev(\s|$)/.test(String(dev ?? ""));
	} catch {
		return false;
	}
}

const ATLAS_DEV = /^(?:(?:\S*\/)?atlas|(?:bunx|npx)\s+atlas)\s+dev(\s[^;&|]*)?$/;
/** A subcommand of `atlas dev`, or a flag, that never starts the TUI. */
const SAFE_FLAGS = /^\s*(status|stop|url|share|proxy)(\s|$)|(^|\s)(--(status|ci|headless)(\s|=|$)|-h(\s|$)|--help(\s|$))/;
const PKG_DEV = /^(?:(?:bun|npm|pnpm|yarn)\s+(?:run\s+)?dev|(?:bunx|npx)\s+atlas\s+dev)(\s|$)/;

/** Returns a block reason when `command` (run from `cwd`) starts the interactive stack. */
function blockReason(command: string, cwd: string): string | undefined {
	const root = findRoot(cwd);
	if (!root) return undefined;
	for (const raw of command.split(/&&|\|\||;|\n/)) {
		const segment = raw.trim().replace(/^(?:\w+=\S*\s+)+/, "");
		const atlasDev = segment.match(ATLAS_DEV);
		if (atlasDev && !SAFE_FLAGS.test(atlasDev[1] ?? "")) {
			return "atlas dev is an interactive TUI: never start it from a shell. Use the atlas MCP tools (atlas_status, atlas_logs, atlas_restart_service, atlas_run_action, atlas_wait_ready, …) or `atlas dev status`, or run the `/atlas:diagnose <service>` prompt. If it is not running, start it with the MCP tool atlas_up.";
		}
		if (PKG_DEV.test(segment) && devScriptIsAtlasDev(root)) {
			return "This project's dev script runs `atlas dev` (interactive TUI) — never start it from a shell. Use the atlas MCP tools (atlas_status, atlas_logs, atlas_restart_service, atlas_run_action, atlas_wait_ready, …) or `atlas dev status` to inspect it, run the `/atlas:diagnose <service>` prompt, and start it with the MCP tool atlas_up if it is down.";
		}
	}
	return undefined;
}

/** The refusal of a command the project declares heavy; `atlas machine queue check` exits 1 with its queued form. */
async function heavyReason(pi: HookApi, command: string, cwd: string): Promise<string | undefined> {
	if (!findRoot(cwd)) return undefined;
	const r = await pi.exec("atlas", ["heavy", "check", "--json", "--", command], { cwd, timeout: EXEC_TIMEOUT_MS });
	if (r.code !== 1) return undefined;
	return (JSON.parse(r.stdout ?? "{}") as { refusal?: string }).refusal;
}

/** The tools `atlas_work::guard` decides; every other one is spared the process. */
const GUARDED_TOOLS: Record<string, true> = { bash: true, write: true, edit: true, ast_edit: true, lsp: true, notebook: true, eval: true, debug: true, github: true };

/**
 * The agent guard's refusal of this call. An `atlas` that is missing, too old or broken has no opinion. A cwd with its
 * own omp extension is left to it: one decision, never two.
 */
function guardRefusal(event: unknown, cwd: string, manager: SessionManager | undefined): string | undefined {
	const e = event as { toolName?: unknown; input?: unknown };
	if (!Object.hasOwn(GUARDED_TOOLS, String(e.toolName)) || existsSync(join(cwd, ".omp", "extensions", "agent-guard.ts"))) return undefined;
	// A subagent owns worktrees as its root session; atlas walks there from the session's header.
	const payload = { toolName: e.toolName, input: e.input, cwd, session_id: manager?.getSessionId?.(), session_header: manager?.getHeader?.() };
	const r = spawnSync("atlas", ["hook", "omp", "guard"], { input: JSON.stringify(payload), encoding: "utf8", timeout: EXEC_TIMEOUT_MS });
	if (r.status !== 0 || !r.stdout) return undefined;
	const answer: unknown = JSON.parse(r.stdout);
	return answer && typeof answer === "object" && "reason" in answer && typeof answer.reason === "string" ? answer.reason : undefined;
}

/** The budget `atlas hook omp stop` gives the light checks, plus room around it. */
const STOP_TIMEOUT_MS = 25_000;

/** What `atlas hook omp <event>` answers. Anything wrong is no answer: the agent is never held by a broken hook. */
function ask(event: string, cwd: string, payload: object, timeout: number): Promise<Record<string, unknown> | undefined> {
	const { promise, resolve: done } = Promise.withResolvers<Record<string, unknown> | undefined>();
	try {
		const child = spawn("atlas", ["hook", "omp", event], { cwd, timeout, stdio: ["pipe", "pipe", "ignore"] });
		let out = "";
		child.stdout.on("data", (d) => (out += d));
		child.on("error", () => done(undefined));
		child.on("close", () => {
			try {
				const answer: unknown = JSON.parse(out);
				done(answer && typeof answer === "object" ? (answer as Record<string, unknown>) : undefined);
			} catch {
				done(undefined);
			}
		});
		child.stdin.on("error", () => {});
		child.stdin.end(JSON.stringify({ cwd, ...payload }));
	} catch {
		done(undefined);
	}
	return promise;
}

/** The shell command a tool call would run; empty when it runs none. */
function commandOf(e: { toolName?: string; input?: { command?: unknown; application?: unknown; args?: unknown; op?: unknown } }): string {
	if (e.toolName === "bash") return String(e.input?.command ?? "");
	if (e.toolName !== "hub" || e.input?.op !== "start") return "";
	// hub starts a named process as `application` + `args[]`, not one command string.
	const args = Array.isArray(e.input.args) ? e.input.args.map(String) : [];
	return [String(e.input.application ?? ""), ...args].join(" ").trim();
}

export default function atlasHook(pi: HookApi): void {
	const seen = new Set<string>();

	// The stop gate (main session only: omp never fires `session_stop` for a subagent). `continue` is capped by omp;
	// atlas itself sends a turn back twice at most.
	pi.on("session_stop", async (event, ctx) => {
		const cwd = String(ctx?.cwd ?? process.cwd());
		if (!findRoot(cwd)) return;
		const e = event as { session_id?: unknown; session_file?: unknown; stop_hook_active?: unknown };
		const answer = await ask("stop", cwd, { session_id: e.session_id, session_file: e.session_file, stop_hook_active: e.stop_hook_active }, STOP_TIMEOUT_MS);
		if (answer?.decision === "block" && typeof answer.reason === "string") return { continue: true, additionalContext: answer.reason };
		if (typeof answer?.systemMessage === "string") pi.sendMessage({ customType: "atlas-context", content: answer.systemMessage, display: true, attribution: "agent" }, { deliverAs: "nextTurn" });
	});

	pi.on("tool_result", async (_event, ctx) => {
		const cwd = String(ctx?.cwd ?? process.cwd());
		const root = findRoot(cwd);
		// Only a project with a running stack has a status file to read.
		if (!root || !existsSync(join(root, ".logs", ".tui-status.json"))) return;
		const answer = await ask("post-tool-use", cwd, { session_id: ctx?.sessionManager?.getSessionId?.() }, EXEC_TIMEOUT_MS);
		if (typeof answer?.additionalContext === "string") return { additionalContext: answer.additionalContext };
	});

	pi.on("before_agent_start", async (_event, ctx) => {
		try {
			const root = findRoot(ctx.cwd ?? process.cwd());
			if (!root) return;
			const sid = String(ctx.sessionManager?.getSessionId?.() ?? "default");
			if (seen.has(sid)) return;
			seen.add(sid);
			// The tree of now is what the first stop compares with.
			await ask("session-start", root, { cwd: ctx.cwd ?? process.cwd(), session_id: sid }, EXEC_TIMEOUT_MS);

			let body: string;
			try {
				const r = await pi.exec("atlas", ["dev", "--status", "--dir", root], { cwd: root, timeout: EXEC_TIMEOUT_MS });
				const out = (r.stdout ?? "").trim();
				if (r.code === 0 && out) {
					const lines = out.split("\n");
					const shown =
						lines.length > MAX_STATUS_LINES
							? [...lines.slice(0, MAX_STATUS_LINES), `… (${lines.length - MAX_STATUS_LINES} more lines)`]
							: lines;
					body = `atlas dev is RUNNING for ${root}:\n${shown.join("\n")}\nUse the atlas MCP tools (atlas_status, atlas_logs, atlas_restart_service, atlas_run_action, atlas_wait_ready, …) to inspect or control it. Never run \`atlas dev\` yourself.`;
				} else {
					body = `atlas dev is NOT running for ${root}. If you need the stack, start it with the atlas MCP tool atlas_up. Never run \`atlas dev\` yourself; the atlas MCP tools and \`atlas dev status\` are safe.`;
				}
			} catch {
				body = `Atlas project at ${root} (atlas.yaml found). Could not read \`atlas dev status\`. Never run \`atlas dev\` yourself; start it with the atlas MCP tool atlas_up and use the atlas MCP tools.`;
			}
			return { message: { customType: "atlas-context", content: body, display: true, attribution: "agent" } };
		} catch {
			return;
		}
	});

	pi.on("tool_call", async (event, ctx) => {
		try {
			const refusal = guardRefusal(event, String(ctx.cwd ?? process.cwd()), ctx.sessionManager);
			if (refusal) return { block: true, reason: refusal };
		} catch {
			// A bug here must not lock the agent out of every tool.
		}
		try {
			const e = event as { toolName?: string; input?: { command?: unknown; cwd?: unknown; application?: unknown; args?: unknown; op?: unknown } };
			const command = commandOf(e);
			if (!command) return;
			const base = String(ctx.cwd ?? process.cwd());
			const cwd = e.input?.cwd ? resolve(base, String(e.input.cwd)) : base;
			const reason = blockReason(command, cwd) ?? (await heavyReason(pi, command, cwd));
			if (reason) return { block: true, reason };
		} catch {
			return;
		}
	});
}
