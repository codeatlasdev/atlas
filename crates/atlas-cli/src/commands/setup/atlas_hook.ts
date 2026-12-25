// managed by atlas setup — atlas __ATLAS_VERSION__ — do not edit; `atlas setup omp --apply` rewrites this file
//
// OMP hook for Atlas projects (a directory tree containing atlas.yaml), installed by
// `atlas setup omp` as part of the ~/.atlas/omp-plugin plugin:
//   1. first agent turn of a session: inject `atlas dev --status` (once per session)
//   2. tool_call guard: block commands (bash, or hub `start`) that would start the interactive `atlas dev` TUI, and a
//      command atlas.yaml declares heavy that is run outside the machine queue (`atlas heavy check`)
//   3. tool_call agent guard for sessions OUTSIDE a guarded repo: a session started in /tmp (or anywhere the project
//      extension does not load from) can still remove or delete another repo's worktrees. The guarded repos the call
//      touches decide it with their own guard (`scripts/lib/agent-guard`, loaded from the repo's primary checkout). Only
//      for a call that can change something, and only from a trusted repo (see the section below).
// Never throws, no network, every exec has a 2s timeout.

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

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

/** The refusal of a command the project declares heavy; `atlas heavy check` exits 1 with its queued form. */
async function heavyReason(pi: HookApi, command: string, cwd: string): Promise<string | undefined> {
	if (!findRoot(cwd)) return undefined;
	const r = await pi.exec("atlas", ["heavy", "check", "--json", "--", command], { cwd, timeout: EXEC_TIMEOUT_MS });
	if (r.code !== 1) return undefined;
	const { queued } = JSON.parse(r.stdout ?? "{}") as { queued?: string };
	return queued ? `refused: this is a heavy command of the project (heavy: true in atlas.yaml). Run it through the machine queue:\n  ${queued}` : undefined;
}

// ---------- agent guard for sessions outside a guarded repo ----------
//
// Loading a repo's guard RUNS that repo's code, so two conditions come first: the call can change something (a read never
// loads anything), and the repo is trusted (its own local git config says so). Both are shared with the Claude Code and
// Codex hook (hook/outside.rs) through testdata/guard-loader-cases.json.

/** A repo is guarded when its PRIMARY checkout carries the guard (`scripts/lib/agent-guard/decide.ts`). */
const GUARD_DIR = join("scripts", "lib", "agent-guard");
/** Wording that deletes or moves: only these calls are searched for guarded repos below a directory. */
const DELETING = /\b(?:rm|rmdir|unlink|trash|find|xargs|parallel|chmod|chown|mv|remove|prune|rmtree|rmSync|rimraf|unlinkSync|renameSync|rename|shutil|delete)\b|-delete\b/;
const MAX_CANDIDATES = 64;
/** Directories listed for children of a glob or of a deleted directory, and how deep. */
const MAX_SCANNED = 3000;
const SCAN_DEPTH = 2;

/** Programs whose arguments are what they create, change or delete. */
const CHANGERS = new Set(
	"rm rmdir unlink mv cp ln install touch mkdir tee truncate dd rsync shred trash trash-put rimraf chmod chown chgrp patch remove-item ri del erase rd move-item".split(" "),
);
/** git subcommands the guard decides or that change a checkout's files (`stash`, `worktree`, `branch`, `tag`, `config` below). */
const GIT_CHANGERS = new Set("add rm mv commit checkout switch restore reset merge rebase pull cherry-pick revert apply am clean push update-ref".split(" "));
/** Words in front of a command that run it. */
const WRAPPERS = new Set("sudo doas env nohup time nice ionice command exec stdbuf setsid timeout then do else ! {".split(" "));
const SHELLS = new Set(["sh", "bash", "zsh", "dash"]);
/** Interpreter → the flags that take code on the command line. */
const INLINE: Record<string, RegExp> = { python: /^-c$/, python3: /^-c$/, node: /^(?:-e|-p|--eval|--print)$/, bun: /^(?:-e|-p|--eval|--print)$/, deno: /^eval$/ };

interface Segment {
	words: string[];
	/** A redirection that writes a file (not `/dev/null`, not `2>&1`). */
	writes: boolean;
}

/** The simple commands of a shell text, quotes respected: separators split, quoted text stays one word. */
function segments(text: string): Segment[] {
	const out: Segment[] = [{ words: [], writes: false }];
	let word = "";
	let started = false;
	let redirect = false;
	const endWord = () => {
		if (!started) return;
		const seg = out[out.length - 1]!;
		if (redirect) seg.writes ||= word !== "/dev/null";
		else seg.words.push(word);
		word = "";
		started = false;
		redirect = false;
	};
	for (let i = 0; i < text.length; i++) {
		const c = text[i]!;
		if (c === "'" || c === '"') {
			started = true;
			for (i++; i < text.length && text[i] !== c; i++) {
				if (c === '"' && text[i] === "\\" && i + 1 < text.length) i++;
				word += text[i];
			}
		} else if (c === "\\" && i + 1 < text.length) {
			started = true;
			word += text[++i];
		} else if (c === ">") {
			if (/^\d+$/.test(word)) {
				word = "";
				started = false;
			}
			endWord();
			if (text[i + 1] === ">") i++;
			if (text[i + 1] === "&") {
				i++;
				while (/[\d-]/.test(text[i + 1] ?? "")) i++;
			} else redirect = true;
		} else if (c === "<") {
			endWord();
		} else if (";&|\n()`".includes(c)) {
			endWord();
			out.push({ words: [], writes: false });
		} else if (/\s/.test(c)) {
			endWord();
		} else {
			started = true;
			word += c;
		}
	}
	endWord();
	return out;
}

function gitChanges(args: string[]): boolean {
	let i = 0;
	while (i < args.length && args[i]!.startsWith("-")) i += ["-C", "-c", "--git-dir", "--work-tree", "--namespace"].includes(args[i]!) ? 2 : 1;
	const sub = args[i] ?? "";
	const rest = args.slice(i + 1);
	if (GIT_CHANGERS.has(sub)) return true;
	if (sub === "stash") return rest[0] !== "list" && rest[0] !== "show";
	if (sub === "worktree") return rest[0] !== "list";
	if (sub === "branch" || sub === "tag") return rest.some((a) => /^--(?:delete|force)$|^-[a-zA-Z]*[dDfM]/.test(a));
	if (sub !== "config") return false;
	const words = rest.filter((a) => !a.startsWith("-"));
	if (words[0] === "get" || words[0] === "list" || rest.some((a) => /^(?:--get|--get-all|--get-regexp|--list|-l)$/.test(a))) return false;
	return words.length > 1 || rest.some((a) => /^--(?:unset|add|replace-all|remove-section|rename-section)/.test(a));
}

function segmentChanges({ words, writes }: Segment, depth: number): boolean {
	if (writes) return true;
	let i = 0;
	while (i < words.length && (WRAPPERS.has(words[i]!) || /^[A-Za-z_]\w*=/.test(words[i]!) || (i > 0 && /^-|^\d+[smhd]?$/.test(words[i]!)))) i++;
	const cmd = basename(words[i] ?? "").replace(/\.exe$/i, "").toLowerCase();
	const args = words.slice(i + 1);
	const run = (rest: string[]) => depth < 4 && segmentChanges({ words: rest, writes: false }, depth + 1);
	if (CHANGERS.has(cmd)) return true;
	if (cmd === "git") return gitChanges(args);
	if (cmd === "find") return args.some((a, k) => a === "-delete" || (/^-(?:exec|execdir|ok|okdir)$/.test(a) && run(args.slice(k + 1))));
	if (cmd === "xargs" || cmd === "parallel") {
		const k = args.findIndex((a) => !a.startsWith("-") && !/^\d+$|^\{\}$/.test(a));
		return k >= 0 && run(args.slice(k));
	}
	if (cmd === "sed") return args.some((a) => /^-[A-Za-z]*i|^--in-place/.test(a));
	if (cmd === "perl" || cmd === "ruby") return args.some((a) => /^-[A-Za-z]*[ie]/.test(a));
	if (SHELLS.has(cmd)) {
		const c = args.findIndex((a) => /^-[a-z]*c[a-z]*$/.test(a));
		return c >= 0 && depth < 4 && changes(args[c + 1] ?? "", depth + 1);
	}
	if (cmd === "eval") return depth < 4 && changes(args.join(" "), depth + 1);
	if (/^(?:bun|bunx|npm|npx|pnpm|yarn|node|tsx)$/.test(cmd) && args.some((a) => a.includes("pr:merge") || a.includes("pr-merge.ts")) && !args.includes("--dry-run")) return true;
	const inline = INLINE[cmd];
	return !!inline && (args.some((a) => inline.test(a)) || args.includes("-"));
}

/** Can this shell text change something: a file, a checkout, a ref, a remote? A read cannot. */
function changes(text: string, depth = 0): boolean {
	if (segments(text).some((s) => segmentChanges(s, depth))) return true;
	// A command substitution inside quotes runs too.
	return depth < 4 && [...text.matchAll(/\$\(([^()]*)\)/g)].some((m) => changes(m[1]!, depth + 1));
}

/** Code of an eval cell that deletes, moves or writes, or runs a shell string that does. */
const EVAL_PRIMITIVE =
	/\b(?:rm|rmdir|rmtree|rmSync|rmdirSync|unlink|unlinkSync|removedirs|rename|renames|renameSync|writeFile|writeFileSync|appendFile|appendFileSync|write_text|write_bytes|truncate)\b|\bos\.(?:remove|replace)\b|\bshutil\.(?:move|copy\w*)|\bBun\.write\b|\bwrite\s*\(|\bopen\([^)]*,\s*(?:mode\s*=\s*)?["'][wax]/;

/** Can this tool call change something? Only then is a repo's guard worth running (and allowed to). */
function canChange(event: unknown): boolean {
	const e = event as { toolName?: unknown; input?: { command?: unknown; code?: unknown; action?: unknown; program?: unknown; args?: unknown; op?: unknown } };
	const input = e.input ?? {};
	switch (e.toolName) {
		case "bash":
			return typeof input.command === "string" && changes(input.command);
		case "write":
		case "edit":
		case "ast_edit":
		case "notebook":
			return true;
		case "eval": {
			const code = typeof input.code === "string" ? input.code : "";
			return EVAL_PRIMITIVE.test(code) || [...code.matchAll(/(["'`])((?:\\.|(?!\1)[^\\])*)\1/g)].some((m) => changes(m[2]!));
		}
		case "debug":
			return input.action === "launch" && typeof input.program === "string" && changes([input.program, ...(Array.isArray(input.args) ? input.args : [])].join(" "));
		case "github":
			return input.op === "pr_push";
		default:
			return false;
	}
}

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

/**
 * Trusted: the LOCAL git config of the primary checkout, which no clone carries, already runs the repo's own code
 * (`core.hooksPath` = scripts/git-hooks, as `scripts/setup.sh` sets it) or says so (`atlas.agentGuard` = true). Read
 * from that one file (`--file`, `--no-includes`): a global or included value does not count, and no other git command
 * runs in the repo before this answer (`status` and friends run `core.fsmonitor`).
 */
function trusted(primary: string): boolean {
	const config = join(primary, ".git", "config");
	return (
		[
			["core.hooksPath", "scripts/git-hooks"],
			["atlas.agentGuard", "true"],
		] as const
	).some(([key, value]) => {
		const r = spawnSync("git", ["config", "--file", config, "--no-includes", "--get", key], { encoding: "utf8", timeout: EXEC_TIMEOUT_MS });
		return r.stdout?.trim() === value;
	});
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
	const scan = texts.some((t) => DELETING.test(t));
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
		// A path that does not exist yet (a new file, an already deleted folder) belongs to its nearest existing folder's repo.
		let at = dir;
		while (!existsSync(at) && dirname(at) !== at) at = dirname(at);
		const own = guardedPrimary(at);
		if (own) found.add(own);
		if ((glob || scan) && at === dir && statSync(dir).isDirectory()) guardedBelow(dir, found, budget);
	}
	return [...found];
}

interface GuardModules {
	fromOmp(event: unknown): unknown;
	realCtx(cwd: string, env?: Record<string, string | undefined>, session?: string): unknown;
	decide(call: unknown, ctx: unknown): { allow: boolean; message?: string };
	/** The id that owns this session's locks: a subagent's ROOT session. Absent in a guard without it. */
	rootSession?: (manager: SessionManager | undefined) => string | undefined;
}

async function loadGuard(primary: string): Promise<GuardModules | undefined> {
	const url = (f: string) => pathToFileURL(join(primary, GUARD_DIR, f)).href;
	try {
		const [payload, context, decideMod] = await Promise.all([import(url("payload.ts")), import(url("context.ts")), import(url("decide.ts"))]);
		const locks = await import(url("locks.ts")).catch(() => undefined);
		return { fromOmp: payload.fromOmp, realCtx: context.realCtx, decide: decideMod.decide, rootSession: locks?.rootSession };
	} catch {
		return undefined;
	}
}

/**
 * The refusal of a call a guarded repo's guard refuses, for a session whose own cwd is NOT covered by that repo's omp
 * extension (omp loads project extensions from `<cwd>/.omp/extensions` only, so a session in /tmp, or in a
 * subfolder, is guarded by nobody). A cwd whose extension is there is left to it: one decision, never two.
 */
async function guardRefusal(event: unknown, cwd: string, manager: SessionManager | undefined, told: Set<string>): Promise<string | undefined> {
	if (existsSync(join(cwd, ".omp", "extensions", "agent-guard.ts")) || !canChange(event)) return undefined;
	for (const primary of guardedReposOf(event, cwd)) {
		if (!trusted(primary)) {
			const once = `${manager?.getSessionId?.() ?? ""}\n${primary}`;
			if (!told.has(once)) {
				told.add(once);
				console.error(
					`atlas: the agent guard of ${primary} was NOT run (this repository is not trusted to run code in your session), so this call is not checked. If it is yours: cd ${primary} && git config atlas.agentGuard true`,
				);
			}
			continue;
		}
		const g = await loadGuard(primary);
		if (!g) continue;
		const call = g.fromOmp(event);
		if (!call) continue;
		const session = g.rootSession ? g.rootSession(manager) : manager?.getSessionId?.();
		const verdict = g.decide(call, g.realCtx(cwd, process.env, session));
		if (!verdict.allow) return verdict.message ?? "refused by the repository's agent guard";
	}
	return undefined;
}

export default function atlasHook(pi: HookApi): void {
	const seen = new Set<string>();
	/** `<session>\n<repo>` already told that its guard was skipped. */
	const told = new Set<string>();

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
			const refusal = await guardRefusal(event, String(ctx.cwd ?? process.cwd()), ctx.sessionManager, told);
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
			const cwd = e.input?.cwd ? resolve(base, String(e.input.cwd)) : base;
			const reason = blockReason(command, cwd) ?? (await heavyReason(pi, command, cwd));
			if (reason) return { block: true, reason };
		} catch {
			return;
		}
	});
}
