// The user-level omp hook (`atlas setup omp` installs crates/atlas-cli/src/commands/setup/atlas_hook.ts in every omp
// session) decides, with a guarded repo's own agent guard, the calls of a session that no project extension covers: the
// disk cleanup that removed 29 worktrees in use ran in /private/tmp, where `.omp/extensions` of the repo never loads.
// The fixture repo's guard here is a stub with the contract's signatures; the last test loads the real modules.
import { afterAll, beforeAll, describe, expect, spyOn, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import atlasHook from "../crates/atlas-cli/src/commands/setup/atlas_hook.ts";

const ROOT = join(import.meta.dir, "..");
// This machine's own grants (`atlas.maintainerOk` in the global git config) must not decide a test.
process.env.GIT_CONFIG_GLOBAL = "/dev/null";

type Handler = (event: unknown, ctx: unknown) => Promise<{ block: true; reason: string } | { message: unknown } | undefined>;
function handlers(exec: () => Promise<{ code: number; stdout?: string }> = async () => ({ code: 1 })): Record<string, Handler> {
	const h: Record<string, Handler> = {};
	atlasHook({
		exec,
		on: (name: string, fn: Handler) => {
			h[name] = fn;
		},
	} as never);
	return h;
}
const toolCall = handlers().tool_call!;

function sh(cwd: string, ...cmd: string[]): string {
	const r = spawnSync(cmd[0]!, cmd.slice(1), { cwd, encoding: "utf8", env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null" } });
	if (r.status !== 0) throw new Error(`${cmd.join(" ")}: ${r.stderr}`);
	return r.stdout.trim();
}

/** Stubs of `scripts/lib/agent-guard/{payload,context,decide}.ts` with the contract's signatures. */
const STUB = {
	"payload.ts": `type Ev = { toolName?: string; input?: { command?: unknown; path?: unknown } };
export function fromOmp(event: unknown) {
	const e = event as Ev;
	if (e?.toolName === "bash" && typeof e.input?.command === "string") return { kind: "bash", command: e.input.command };
	if (e?.toolName === "write" && typeof e.input?.path === "string") return { kind: "write", paths: [e.input.path] };
	return undefined;
}
`,
	"context.ts": `export function realCtx(cwd: string, env: Record<string, string | undefined> = process.env, session?: string) {
	return { cwd, session, log: env.STUB_LOG };
}
`,
	"decide.ts": `import { appendFileSync } from "node:fs";
type Call = { kind: string; command?: string; paths?: string[] };
type Ctx = { cwd: string; session?: string; log?: string };
export function decide(call: Call, ctx: Ctx) {
	if (ctx.log) appendFileSync(ctx.log, JSON.stringify({ cwd: ctx.cwd, session: ctx.session ?? null }) + "\\n");
	const text = call.command ?? (call.paths ?? []).join(" ");
	if (/worktree remove .*--force|worktree remove --force|\\brm -[rf]+ /.test(text)) return { allow: false, action: "delete", message: "STUB-GUARD refused: that deletes a checkout somebody uses" };
	return { allow: true };
}
`,
};

let tmp: string;
let repo: string; // primary checkout, guarded
let sibling: string; // a linked worktree of it
let plain: string; // a repo with no guard
let outside: string; // a session cwd in no repo
let log: string;

function makeRepo(dir: string, guard: Record<string, string> | undefined) {
	mkdirSync(dir, { recursive: true });
	sh(dir, "git", "init", "-q", "-b", "main", ".");
	writeFileSync(join(dir, "f.txt"), "x\n");
	if (guard) {
		mkdirSync(join(dir, "scripts/lib/agent-guard"), { recursive: true });
		for (const [name, text] of Object.entries(guard)) writeFileSync(join(dir, "scripts/lib/agent-guard", name), text);
		mkdirSync(join(dir, ".omp/extensions"), { recursive: true });
		writeFileSync(join(dir, ".omp/extensions/agent-guard.ts"), "export default function () {}\n");
		// What `scripts/setup.ts` does in a checkout: the trust the loader asks for before it runs the repo's code.
		sh(dir, "git", "config", "core.hooksPath", "scripts/git-hooks");
	}
	sh(dir, "git", "add", ".");
	sh(dir, "git", "-c", "user.email=a@b", "-c", "user.name=n", "commit", "-qm", "base");
}

beforeAll(() => {
	tmp = realpathSync(mkdtempSync(join(tmpdir(), "atlas-hook-")));
	repo = join(tmp, "work", "shop");
	makeRepo(repo, STUB);
	sibling = join(tmp, "work", "shop-wt-feature");
	sh(repo, "git", "worktree", "add", "-q", "-b", "feature", sibling);
	plain = join(tmp, "work", "plain");
	makeRepo(plain, undefined);
	outside = join(tmp, "elsewhere");
	mkdirSync(outside);
	log = join(tmp, "decisions.log");
	process.env.STUB_LOG = log;
});
afterAll(() => {
	delete process.env.STUB_LOG;
	rmSync(tmp, { recursive: true, force: true });
});

const bash = (command: string, cwd?: string) => ({ toolName: "bash", input: { command, ...(cwd ? { cwd } : {}) } });
const session = (id = "session-1") => ({ sessionManager: { getSessionId: () => id } });
const ctxAt = (cwd: string, id?: string) => ({ cwd, ...session(id) });
const decisions = () => (existsSync(log) ? readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l)) : []);

describe("a session outside any repo (the 29 worktrees incident)", () => {
	test("`git -C <checkout> worktree remove --force <sibling>` is blocked with the guard's message", async () => {
		const r = await toolCall(bash(`git -C ${repo} worktree remove --force ${sibling}`), ctxAt(outside));
		expect(r).toEqual({ block: true, reason: expect.stringContaining("STUB-GUARD refused") });
		expect(existsSync(sibling)).toBe(true);
	});

	test("`rm -rf <checkout>` is blocked", async () => {
		expect(await toolCall(bash(`rm -rf ${sibling}`), ctxAt(outside))).toMatchObject({ block: true });
		expect(await toolCall(bash(`rm -rf ${repo}`), ctxAt(outside))).toMatchObject({ block: true });
	});

	test("a glob names the checkouts in its directory: `rm -rf <dir>/shop-wt-*`", async () => {
		expect(await toolCall(bash(`rm -rf ${join(tmp, "work")}/shop-wt-*`), ctxAt(outside))).toMatchObject({ block: true });
	});

	test("a delete of a folder that CONTAINS checkouts is found below it", async () => {
		expect(await toolCall(bash(`rm -rf ${tmp}`), ctxAt(outside))).toMatchObject({ block: true });
		expect(await toolCall(bash(`cd ${join(tmp, "work")} && rm -rf ./shop-wt-feature`), ctxAt(outside))).toMatchObject({ block: true });
	});

	test("a relative path and `~` are resolved from the session's cwd and home", async () => {
		expect(await toolCall(bash("rm -rf ../work/shop-wt-feature"), ctxAt(outside))).toMatchObject({ block: true });
	});

	test("calls that touch no guarded repo are nobody's business", async () => {
		for (const command of [`rm -rf ${plain}`, `git -C ${plain} worktree remove --force ${plain}-x`, "ls /tmp", "echo hi", `git -C ${repo} status`]) {
			expect(await toolCall(bash(command), ctxAt(outside))).toBeUndefined();
		}
	});

	test("a write into a checkout goes to the guard too", async () => {
		const r = await toolCall({ toolName: "write", input: { path: join(repo, "new.txt"), content: "x" } }, ctxAt(outside));
		expect(r).toBeUndefined(); // the stub allows writes: the call reached it and its verdict stood
		expect(decisions().at(-1)).toMatchObject({ cwd: outside });
	});

	test("the session id reaches the guard", async () => {
		await toolCall(bash(`git -C ${repo} stash`), ctxAt(outside, "01a2490f-aaaa"));
		expect(decisions().at(-1)).toEqual({ cwd: outside, session: "01a2490f-aaaa" });
	});
});

describe("the session that owns the locks", () => {
	// An omp subagent's worktrees are locked under its ROOT session; the guard's `rootSession` says which that is.
	test("is the one the repo's `rootSession` names for the session manager", async () => {
		const rooted = join(tmp, "work", "rooted");
		makeRepo(rooted, {
			...STUB,
			"locks.ts": `type Manager = { getSessionId(): string; getHeader(): { parent?: string } };
export function rootSession(manager: Manager | undefined) {
	return manager ? (manager.getHeader().parent ?? manager.getSessionId()) : undefined;
}
`,
		});
		const sessionManager = { getSessionId: () => "sub-1", getHeader: () => ({ parent: "root-1" }) };
		await toolCall(bash(`git -C ${rooted} stash`), { cwd: outside, sessionManager });
		expect(decisions().at(-1)).toEqual({ cwd: outside, session: "root-1" });
	});
});

// Loading a guard runs the repo's code. The cases are shared with the Claude Code / Codex hook (hook/outside.rs): which
// commands run it at all, which repos are trusted to, and that a skipped repo is said out loud, never silently.
describe("which calls run a repo's guard code (testdata/guard-loader-cases.json)", () => {
	const table = JSON.parse(readFileSync(join(ROOT, "testdata/guard-loader-cases.json"), "utf8")) as {
		cases: { name: string; command: string; ran: boolean; refused: boolean; warned: boolean }[];
	};
	const KINDS = ["trusted", "opted", "untrusted", "global", "included", "elsehooks"] as const;
	// The stub writes a marker the moment it is imported: each case gets fresh copies, so a cached module hides nothing.
	const marked = {
		...STUB,
		"payload.ts": `import { writeFileSync } from "node:fs";
import { join } from "node:path";
writeFileSync(join(import.meta.dir, "../../../ran"), "x");
${STUB["payload.ts"]}`,
	};
	let templates: string;
	let globalConfig: string | undefined;

	beforeAll(() => {
		templates = join(tmp, "templates");
		for (const kind of KINDS) {
			const dir = join(templates, kind);
			makeRepo(dir, marked);
			if (kind !== "trusted") sh(dir, "git", "config", "--unset", "core.hooksPath");
		}
		sh(join(templates, "opted"), "git", "config", "atlas.agentGuard", "true");
		writeFileSync(join(templates, "included", ".git", "extra"), "[core]\n\thooksPath = scripts/git-hooks\n[atlas]\n\tagentGuard = true\n");
		sh(join(templates, "included"), "git", "config", "include.path", "extra");
		sh(join(templates, "elsehooks"), "git", "config", "core.hooksPath", "../scripts/git-hooks");
		writeFileSync(join(templates, "gitconfig"), "[core]\n\thooksPath = scripts/git-hooks\n[atlas]\n\tagentGuard = true\n");
		globalConfig = process.env.GIT_CONFIG_GLOBAL;
		process.env.GIT_CONFIG_GLOBAL = join(templates, "gitconfig");
	});
	afterAll(() => {
		if (globalConfig === undefined) delete process.env.GIT_CONFIG_GLOBAL;
		else process.env.GIT_CONFIG_GLOBAL = globalConfig;
	});

	test.each(table.cases.map((c, i) => [c.name, i, c] as const))("%s", async (_name, i, c) => {
		const dir = join(tmp, "case", String(i));
		const kind = KINDS.find((k) => c.command.includes(`{${k}}`))!;
		const at = join(dir, kind);
		cpSync(join(templates, kind), at, { recursive: true });
		const said = spyOn(console, "error").mockImplementation(() => {});
		try {
			const run = () => toolCall(bash(c.command.replaceAll(`{${kind}}`, at)), ctxAt(outside, `case-${i}`));
			const verdict = await run();
			expect({ ran: existsSync(join(at, "ran")), refused: verdict !== undefined }).toEqual({ ran: c.ran, refused: c.refused });
			const warnings = () => said.mock.calls.filter(([m]) => String(m).includes(at));
			expect(warnings().length).toBe(c.warned ? 1 : 0);
			if (c.warned) {
				expect(String(warnings()[0]![0])).toContain("git config atlas.agentGuard true");
				await run();
				expect(warnings().length).toBe(1); // once per session
			}
		} finally {
			said.mockRestore();
		}
	});

	test("an eval cell that only reads runs nothing; one that deletes is decided", async () => {
		const at = join(tmp, "case", "eval", "trusted");
		cpSync(join(templates, "trusted"), at, { recursive: true });
		const cell = (code: string) => toolCall({ toolName: "eval", input: { language: "py", code } }, ctxAt(outside));
		await cell(`print(open("${at}/f.txt").read().replace("x", "y"))`);
		expect(existsSync(join(at, "ran"))).toBe(false);
		await cell(`import shutil\nshutil.rmtree("${at}")`);
		expect(existsSync(join(at, "ran"))).toBe(true);
	});

	test("read tools run nothing", async () => {
		const at = join(tmp, "case", "read", "trusted");
		cpSync(join(templates, "trusted"), at, { recursive: true });
		for (const toolName of ["read", "grep", "glob", "lsp"]) {
			await toolCall({ toolName, input: { path: join(at, "f.txt"), pattern: "rm -rf" } }, ctxAt(outside));
		}
		expect(existsSync(join(at, "ran"))).toBe(false);
	});
});

describe("a session the project extension already covers", () => {
	test("is left to the extension: no second decision", async () => {
		const before = decisions().length;
		expect(await toolCall(bash(`git -C ${repo} worktree remove --force ${sibling}`), ctxAt(repo))).toBeUndefined();
		expect(decisions().length).toBe(before);
	});

	test("a session in a subfolder of the repo is NOT covered (omp loads extensions from the exact cwd): the loader decides", async () => {
		mkdirSync(join(repo, "docs"), { recursive: true });
		const r = await toolCall(bash(`git -C ${repo} worktree remove --force ${sibling}`), ctxAt(join(repo, "docs")));
		expect(r).toMatchObject({ block: true });
	});
});

describe("the hook never throws", () => {
	test("malformed events and contexts", async () => {
		const cyc: Record<string, unknown> = { toolName: "bash" };
		cyc.input = { command: cyc };
		const events: unknown[] = [undefined, null, 5, "x", [], {}, { toolName: "bash" }, { toolName: "bash", input: null }, { toolName: "bash", input: { command: 5 } }, { toolName: "write", input: { path: {} } }, cyc, bash("\0\0 ~~ //// '\"")];
		for (const e of events) {
			for (const ctx of [undefined, null, {}, { cwd: 5 }, { cwd: "/nope/does/not/exist", sessionManager: { getSessionId: () => { throw new Error("boom"); } } }, ctxAt(outside)]) {
				await toolCall(e, ctx);
			}
		}
	});

	test("a guard that throws or is missing lets the call through", async () => {
		const broken = join(tmp, "work", "broken");
		makeRepo(broken, { "payload.ts": "export function fromOmp() { throw new Error('bug'); }\n", "context.ts": "export const realCtx = () => ({});\n", "decide.ts": "export const decide = () => ({ allow: true });\n" });
		expect(await toolCall(bash(`rm -rf ${broken}`), ctxAt(outside))).toBeUndefined();
		const unloadable = join(tmp, "work", "unloadable");
		makeRepo(unloadable, { "payload.ts": "this is not typescript (\n", "context.ts": "", "decide.ts": "" });
		expect(await toolCall(bash(`rm -rf ${unloadable}`), ctxAt(outside))).toBeUndefined();
	});

	test("the atlas dev guard still works", async () => {
		const project = join(tmp, "project");
		mkdirSync(project);
		writeFileSync(join(project, "atlas.yaml"), "name: p\n");
		expect(await toolCall(bash("atlas dev"), ctxAt(project))).toMatchObject({ block: true, reason: expect.stringContaining("interactive TUI") });
		expect(await toolCall(bash("atlas dev --status"), ctxAt(project))).toBeUndefined();
	});
});

// The real modules of this checkout, in a fixture repo. Until the guard takes the session id (`realCtx(cwd, env, session)`,
// the lock rules) it cannot decide outside a repo, so the test says so and skips.
const realModules = join(ROOT, "scripts/lib/agent-guard");
const realHasSession = existsSync(join(realModules, "context.ts")) && /export function realCtx\([^)]*\bsession\b/.test(readFileSync(join(realModules, "context.ts"), "utf8"));
if (!realHasSession) console.warn("atlas-hook.test.ts: skipping the real guard test: scripts/lib/agent-guard/context.ts realCtx has no `session` parameter yet (the worktree lock rules are not on this branch)");

describe("the real guard modules", () => {
	test.skipIf(!realHasSession)("block a forced worktree removal and an rm -rf of a checkout from outside any repo", async () => {
		// The guard lets an agent do anything in a temp dir, where the other fixtures live: this one sits under the checkout's
		// gitignored `target/`. Forward slashes: the guard reads a shell command, where a backslash is an escape.
		mkdirSync(join(ROOT, "target"), { recursive: true });
		const work = mkdtempSync(join(ROOT, "target", "atlas-hook-real-")).replaceAll("\\", "/");
		const real = `${work}/real`;
		makeRepo(real, {});
		cpSync(realModules, join(real, "scripts/lib/agent-guard"), { recursive: true });
		writeFileSync(join(real, ".omp/extensions/agent-guard.ts"), "export default function () {}\n");
		sh(real, "git", "config", "core.hooksPath", "scripts/git-hooks");
		const wt = `${work}/real-wt-x`;
		sh(real, "git", "worktree", "add", "-q", "--lock", "--reason", "owner=session:other work", "-b", "x", wt);
		try {
			const rm = await toolCall(bash(`git -C ${real} worktree remove --force ${wt}`), ctxAt(outside, "mine"));
			expect(rm).toMatchObject({ block: true });
			expect(await toolCall(bash(`rm -rf ${wt}`), ctxAt(outside, "mine"))).toMatchObject({ block: true });
		} finally {
			rmSync(work, { recursive: true, force: true });
		}
	});
});

// #1460: in a repo with no guard of its own, what atlas.yaml declares heavy is answered by `atlas heavy check`.
test("a heavy command of an Atlas project is refused with the queued form atlas gives, and only then", async () => {
	const project = mkdtempSync(join(tmpdir(), "atlas-hook-heavy-"));
	writeFileSync(join(project, "atlas.yaml"), "name: demo\n");
	const call = { toolName: "bash", input: { command: "bun run check" } };
	const queued = "atlas run --heavy --label check -- bun run check";
	const refuses = handlers(async () => ({ code: 1, stdout: JSON.stringify({ queued, refusal: `refused:\n  ${queued}` }) })).tool_call!;
	expect(await refuses(call, { cwd: project })).toMatchObject({ block: true, reason: expect.stringContaining(queued) });
	const passes = handlers(async () => ({ code: 0, stdout: '{"queued":null}' })).tool_call!;
	expect(await passes(call, { cwd: project })).toBeUndefined();
	rmSync(project, { recursive: true, force: true });
});
