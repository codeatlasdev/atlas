// managed by atlas setup — atlas __ATLAS_VERSION__ — do not edit; `atlas setup omp --apply` rewrites this file
//
// OMP hook for Atlas projects (a directory tree containing atlas.yaml), installed by
// `atlas setup omp` as part of the ~/.atlas/omp-plugin plugin:
//   1. first agent turn of a session: inject `atlas dev --status` (once per session)
//   2. tool_call guard: block commands (bash, or hub `start`) that would start the interactive `atlas dev` TUI
//   3. tool_call agent guard for sessions OUTSIDE a guarded repo: a session started in /tmp (or anywhere the project
//      extension does not load from) can still remove or delete another repo's worktrees. The guarded repos the call
//      touches decide it with their own guard (`scripts/lib/agent-guard`, loaded from the repo's primary checkout).
// Never throws, no network, every exec has a 2s timeout.

import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const CONFIG_FILE = "atlas.yaml";
const EXEC_TIMEOUT_MS = 2000;
const MAX_STATUS_LINES = 25;

// Minimal structural slice of OMP's ExtensionAPI / ExtensionContext used here.
interface HookContext {
	cwd?: string;
	sessionManager?: { getSessionId?: () => string };
}
interface ExecResult {
	stdout?: string;
	code: number;
}
interface HookApi {
	exec(command: string, args: string[], options?: { cwd?: string; timeout?: number }): Promise<ExecResult>;
	on(event: "before_agent_start", handler: (event: unknown, ctx: HookContext) => Promise<unknown>): void;
	on(event: "tool_call", handler: (event: unknown, ctx: HookContext) => Promise<unknown>): void;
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
const SAFE_FLAGS = /(^|\s)(--(status|ci|headless)(\s|=|$)|-h(\s|$)|--help(\s|$))/;
const PKG_DEV = /^(?:(?:bun|npm|pnpm|yarn)\s+(?:run\s+)?dev|(?:bunx|npx)\s+atlas\s+dev)(\s|$)/;

/** Returns a block reason when `command` (run from `cwd`) starts the interactive stack. */
function blockReason(command: string, cwd: string): string | undefined {
	const root = findRoot(cwd);
	if (!root) return undefined;
	for (const raw of command.split(/&&|\|\||;|\n/)) {
		const segment = raw.trim().replace(/^(?:\w+=\S*\s+)+/, "");
		const atlasDev = segment.match(ATLAS_DEV);
		if (atlasDev && !SAFE_FLAGS.test(atlasDev[1] ?? "")) {
			return "atlas dev is an interactive TUI: never start it from a shell. Use the atlas MCP tools (atlas_status, atlas_logs, atlas_restart_service, atlas_run_action, atlas_wait_ready, …) or `atlas dev --status`, or run the `/atlas:diagnose <service>` prompt. If it is not running, start it with the MCP tool atlas_up.";
		}
		if (PKG_DEV.test(segment) && devScriptIsAtlasDev(root)) {
			return "This project's dev script runs `atlas dev` (interactive TUI) — never start it from a shell. Use the atlas MCP tools (atlas_status, atlas_logs, atlas_restart_service, atlas_run_action, atlas_wait_ready, …) or `atlas dev --status` to inspect it, run the `/atlas:diagnose <service>` prompt, and start it with the MCP tool atlas_up if it is down.";
		}
	}
	return undefined;
}


// ---------- agent guard for sessions outside a guarded repo ----------

/** A repo is guarded when its PRIMARY checkout carries the guard (`scripts/lib/agent-guard/decide.ts`). */
const GUARD_DIR = join("scripts", "lib", "agent-guard");
/** Wording that can delete, move or rewrite files: only these calls are searched for guarded repos below a directory. */
const MUTATING = /\b(?:rm|rmdir|unlink|trash|find|xargs|parallel|chmod|chown|mv|remove|prune|rmtree|rmSync|rimraf|unlinkSync|renameSync|rename|writeFile\w*|shutil|delete)\b|-delete\b/;
const MAX_CANDIDATES = 64;
/** Directories listed for children of a glob or of a recursively deleted directory, and how deep. */
const MAX_SCANNED = 3000;
const SCAN_DEPTH = 2;

/** The primary checkout of the repo whose checkout contains `dir`, or undefined when `dir` is in no git checkout. */
function primaryOf(dir: string): string | undefined {
	let d = dir;
	for (let i = 0; i < 64; i++) {
		const dotGit = join(d, ".git");
		try {
			const st = statSync(dotGit);
			if (st.isDirectory()) return d;
			if (st.isFile()) {
				// A linked worktree: `gitdir: <primary>/.git/worktrees/<name>`.
				const m = /^gitdir:\s*(.+?)\s*$/m.exec(readFileSync(dotGit, "utf8"));
				const common = m ? /^(.*)[\\/]\.git[\\/]worktrees[\\/][^\\/]+$/.exec(resolve(d, m[1]!)) : null;
				return common ? common[1]! : d;
			}
		} catch {
			// not here: go up
		}
		const parent = dirname(d);
		if (parent === d) return undefined;
		d = parent;
	}
	return undefined;
}

function guardedPrimary(dir: string): string | undefined {
	const primary = primaryOf(dir);
	return primary && existsSync(join(primary, GUARD_DIR, "decide.ts")) ? primary : undefined;
}

/** Path-looking words of a command: absolute, `~`, relative with a slash, and what follows `-C`, `--work-tree`, `--git-dir`, `GIT_DIR=`. */
function pathWords(text: string): string[] {
	const out = new Set<string>();
	for (const w of text.split(/[\s"'`;&|()<>=,]+/)) {
		if (!w || w.length > 1024) continue;
		if (w === "~" || w.startsWith("~/") || isAbsolute(w) || /^\.{1,2}\//.test(w) || (w.includes("/") && !w.startsWith("-") && !w.includes("://"))) out.add(w);
	}
	for (const m of text.matchAll(/(?:^|\s)-C\s+("[^"]+"|'[^']+'|\S+)|--(?:work-tree|git-dir)[= ]("[^"]+"|'[^']+'|\S+)|\bGIT_(?:DIR|WORK_TREE)=("[^"]+"|'[^']+'|\S+)/g)) {
		const v = (m[1] ?? m[2] ?? m[3] ?? "").replace(/^["']|["']$/g, "");
		if (v) out.add(v);
	}
	return [...out];
}

/** Every string of a tool's input that can name a path (`path`, `file_path`, `cwd`, `paths[]`, a command…). */
function inputStrings(input: unknown, out: string[] = [], depth = 0): string[] {
	if (typeof input === "string") out.push(input);
	else if (depth < 4 && input && typeof input === "object") {
		for (const v of Object.values(input as Record<string, unknown>)) inputStrings(v, out, depth + 1);
	}
	return out;
}

function expand(word: string, cwd: string): string {
	const home = homedir();
	const w = word === "~" ? home : word.startsWith("~/") ? join(home, word.slice(2)) : word;
	return resolve(cwd, w);
}

/** The guarded repos below `dir` (a directory a call lists or deletes), at most `SCAN_DEPTH` levels and `budget.left` entries. */
function guardedBelow(dir: string, found: Set<string>, budget: { left: number }, depth = 1): void {
	let names: string[];
	try {
		names = readdirSync(dir);
	} catch {
		return;
	}
	for (const name of names) {
		if (budget.left-- <= 0) return;
		if (name === "node_modules" || name === ".git") continue;
		const child = join(dir, name);
		if (existsSync(join(child, ".git"))) {
			const p = guardedPrimary(child);
			if (p) found.add(p);
		} else if (depth < SCAN_DEPTH) {
			guardedBelow(child, found, budget, depth + 1);
		}
	}
}

/** The primary checkouts of the guarded repos the call touches. */
function guardedReposOf(event: unknown, cwd: string): string[] {
	const e = event as { input?: unknown };
	const texts = inputStrings(e.input);
	const found = new Set<string>();
	const budget = { left: MAX_SCANNED };
	const scan = texts.some((t) => MUTATING.test(t));
	const words = new Set<string>();
	for (const t of texts) for (const w of pathWords(t)) words.add(w);
	// A bare path as the whole value of a field (`path`, `file_path`) has no slash when it is relative.
	for (const t of texts) if (t.length < 1024 && !/\s/.test(t) && t) words.add(t);
	let n = 0;
	for (const word of words) {
		if (n++ >= MAX_CANDIDATES) break;
		const glob = /[*?[{]/.exec(word);
		// A glob stands for its directory's children: `~/Projetos/x/atlas-wt-*` names every checkout there.
		const literal = glob ? word.slice(0, glob.index) : word;
		const dir = expand(glob ? (literal.endsWith("/") ? literal : dirname(literal)) : literal, cwd);
		if (!existsSync(dir)) continue;
		const own = guardedPrimary(dir);
		if (own) found.add(own);
		if ((glob || scan) && statSync(dir).isDirectory()) guardedBelow(dir, found, budget);
	}
	return [...found];
}

interface GuardModules {
	fromOmp(event: unknown): unknown;
	realCtx(cwd: string, env?: Record<string, string | undefined>, session?: string): unknown;
	decide(call: unknown, ctx: unknown): { allow: boolean; message?: string };
	sessionAware: boolean;
}

async function loadGuard(primary: string): Promise<GuardModules | undefined> {
	const url = (f: string) => pathToFileURL(join(primary, GUARD_DIR, f)).href;
	try {
		const [payload, context, decideMod] = await Promise.all([import(url("payload.ts")), import(url("context.ts")), import(url("decide.ts"))]);
		const realCtx = context.realCtx as GuardModules["realCtx"];
		return {
			fromOmp: payload.fromOmp,
			realCtx,
			decide: decideMod.decide,
			// A guard from before the lock rules does not take the session id (its realCtx has no `session` parameter).
			sessionAware: /^[^{]*\bsession\b/.test(String(realCtx)),
		};
	} catch {
		return undefined;
	}
}

/**
 * The refusal of a call a guarded repo's guard refuses, for a session whose own cwd is NOT covered by that repo's omp
 * extension (omp loads project extensions from `<cwd>/.omp/extensions` only, so a session in /tmp, or in a
 * subfolder, is guarded by nobody). A cwd whose extension is there is left to it: one decision, never two.
 */
async function guardRefusal(event: unknown, cwd: string, session: string | undefined): Promise<string | undefined> {
	if (existsSync(join(cwd, ".omp", "extensions", "agent-guard.ts"))) return undefined;
	for (const primary of guardedReposOf(event, cwd)) {
		const g = await loadGuard(primary);
		if (!g) continue;
		const call = g.fromOmp(event);
		if (!call) continue;
		const verdict = g.decide(call, g.realCtx(cwd, process.env, g.sessionAware ? session : undefined));
		if (!verdict.allow) return verdict.message ?? "refused by the repository's agent guard";
	}
	return undefined;
}

export default function atlasHook(pi: HookApi): void {
	const seen = new Set<string>();

	pi.on("before_agent_start", async (_event, ctx) => {
		try {
			const root = findRoot(ctx.cwd ?? process.cwd());
			if (!root) return;
			const sid = String(ctx.sessionManager?.getSessionId?.() ?? "default");
			if (seen.has(sid)) return;
			seen.add(sid);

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
					body = `atlas dev is NOT running for ${root}. If you need the stack, start it with the atlas MCP tool atlas_up. Never run \`atlas dev\` yourself; the atlas MCP tools and \`atlas dev --status\` are safe.`;
				}
			} catch {
				body = `Atlas project at ${root} (atlas.yaml found). Could not read \`atlas dev --status\`. Never run \`atlas dev\` yourself; start it with the atlas MCP tool atlas_up and use the atlas MCP tools.`;
			}
			return { message: { customType: "atlas-context", content: body, display: true, attribution: "agent" } };
		} catch {
			return;
		}
	});

	pi.on("tool_call", async (event, ctx) => {
		try {
			const refusal = await guardRefusal(event, String(ctx.cwd ?? process.cwd()), ctx.sessionManager?.getSessionId?.());
			if (refusal) return { block: true, reason: refusal };
		} catch {
			// A bug here must not lock the agent out of every tool: the repository's own guard still runs in its tree.
		}
		try {
			const e = event as { toolName?: string; input?: { command?: unknown; cwd?: unknown; application?: unknown; args?: unknown; op?: unknown } };
			let command = "";
			if (e.toolName === "bash") {
				command = String(e.input?.command ?? "");
			} else if (e.toolName === "hub" && e.input?.op === "start") {
				// hub starts a named process as `application` + `args[]`, not one command string.
				const args = Array.isArray(e.input.args) ? e.input.args.map(String) : [];
				command = [String(e.input.application ?? ""), ...args].join(" ").trim();
			}
			if (!command) return;
			const base = String(ctx.cwd ?? process.cwd());
			const reason = blockReason(command, e.input?.cwd ? resolve(base, String(e.input.cwd)) : base);
			if (reason) return { block: true, reason };
		} catch {
			return;
		}
	});
}
