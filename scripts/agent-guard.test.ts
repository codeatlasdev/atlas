import { describe, expect, spyOn, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { type Ctx, parseOverride, realCtx } from "./lib/agent-guard/context";
import { type Call, decide, type Verdict } from "./lib/agent-guard/decide";
import { dirLink, git, ompSession } from "./lib/agent-guard/fixture";
import { lockOwner, rootSession } from "./lib/agent-guard/locks";
import { fromMsys } from "./lib/agent-guard/paths";
import { fromHook, fromOmp, hookSession } from "./lib/agent-guard/payload";
import { decidePush, parsePushLines } from "./lib/agent-guard/prepush";
import { parseShell } from "./lib/agent-guard/shell";
import { CLAUDE_CLASSIFIED, CLAUDE_DECIDED, CODEX_DECIDED, OMP_CLASSIFIED, OMP_DECIDED } from "./lib/agent-guard/tools";

// The developer's own global git config may grant actions on this machine (`atlas.maintainerOk`): the rules are tested
// without it, and the grant with a config file of its own.
process.env.GIT_CONFIG_GLOBAL = "/dev/null";

// ── the table ────────────────────────────────────────────────────────────────────────────────────────────────
// testdata/agent-guard-cases.json is the contract: atlas_work::guard answers the same file. It runs on a real repository,
// because the rules are about where paths really land.
type Step =
	| { repo: string }
	| { worktree: string; branch: string | null; lock?: string | null }
	| { dir: string }
	| { file: string; content: string }
	| { link: string; to: string; unix?: boolean };

interface Case {
	cwd: string;
	session?: string;
	env?: Record<string, string>;
	grant?: string;
	scratch?: string[];
	deny_primary?: boolean;
	harness: "claude" | "codex" | "omp" | "git";
	bash?: string;
	call_cwd?: string;
	write?: string[];
	payload?: unknown;
	push?: string[];
	ancestor?: boolean;
	unix?: boolean;
	os?: string[];
	expect: string;
	message?: string;
}

const win = process.platform === "win32";
const table: { setup: Step[]; strict: Step[]; cases: Case[] } = JSON.parse(readFileSync(join(import.meta.dir, "..", "testdata", "agent-guard-cases.json"), "utf8"));

const base = realpathSync.native(mkdtempSync(join(tmpdir(), "guard-cases-")));
const outside = realpathSync.native(mkdtempSync(join(tmpdir(), "outside-")));
const temp = realpathSync.native(tmpdir());

function build(steps: Step[]): void {
	for (const s of steps) {
		if ("repo" in s) {
			const main = join(base, s.repo);
			mkdirSync(main, { recursive: true });
			git(main, "init", "-q", "-b", "main");
			git(main, "commit", "-q", "--allow-empty", "-m", "base");
		} else if ("worktree" in s) {
			const branch = s.branch === null ? ["--detach"] : ["-b", s.branch];
			const lock = typeof s.lock === "string" ? ["--lock", "--reason", s.lock] : [];
			git(join(base, "atlas"), "worktree", "add", "-q", ...branch, ...lock, join(base, s.worktree));
		} else if ("dir" in s) mkdirSync(join(base, s.dir), { recursive: true });
		else if ("file" in s) writeFileSync(join(base, s.file), s.content);
		else if (!(s.unix && win)) dirLink(join(base, s.to), join(base, s.link));
	}
}
build([...table.setup, ...table.strict]);

// Shell text: a backslash escapes, so on Windows the paths in a command are written with slashes, as Git Bash does.
const fill = (text: string, slashes = false) => {
	let out = text;
	for (const [name, dir] of Object.entries({ base, outside, tmp: temp, home: homedir() })) out = out.replaceAll(`{${name}}`, slashes ? dir.replaceAll("\\", "/") : dir);
	return out;
};
const filled = (v: unknown): unknown =>
	typeof v === "string" ? fill(v) : Array.isArray(v) ? v.map(filled) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, filled(x)])) : v;
const slashed = (s: string) => (win ? s.replaceAll("\\", "/") : s);

function answer(c: Case): Verdict {
	const env: Record<string, string> = { ...c.env };
	if (c.grant) {
		const config = join(base, `grant-${c.grant}`);
		writeFileSync(config, `[atlas]\n\tmaintainerOk = ${c.grant}\n`);
		env.GIT_CONFIG_GLOBAL = config;
	}
	const real = realCtx(fill(c.cwd), env, c.session);
	const ctx: Ctx = c.scratch ? { ...real, scratch: c.scratch.map((d) => fill(d)) } : real;
	if (c.harness === "git") return decidePush(parsePushLines(`${(c.push ?? []).join("\n")}\n`), ctx, () => c.ancestor ?? true);
	let call: Call | undefined;
	if (c.bash !== undefined) call = { kind: "bash", command: fill(c.bash, true), cwd: c.call_cwd && fill(c.call_cwd) };
	else if (c.write) call = { kind: "write", paths: c.write.map((p) => fill(p)) };
	else call = c.harness === "omp" ? fromOmp(filled(c.payload)) : fromHook(filled(c.payload));
	return call ? decide(call, ctx) : { allow: true };
}

function check(c: Case): void {
	const main = join(base, "atlas");
	if (c.deny_primary) git(main, "config", "atlas.agentWrites", "deny");
	try {
		const v = answer(c);
		expect(v.allow ? "allow" : v.action, v.allow ? "" : v.message).toBe(c.expect);
		if (!v.allow && c.message) expect(slashed(v.message)).toContain(slashed(fill(c.message)));
	} finally {
		if (c.deny_primary) git(main, "config", "--unset", "atlas.agentWrites");
	}
}

describe("the table of cases", () => {
	for (const [i, c] of table.cases.entries()) {
		const skip = (c.unix && win) || (c.os && !c.os.includes(win ? "windows" : process.platform === "darwin" ? "macos" : "linux"));
		const what = c.bash ?? c.write?.join(" ") ?? c.push?.join(" ") ?? JSON.stringify(c.payload);
		test.skipIf(!!skip)(`${i} ${c.cwd.replace("{base}/", "")} -> ${c.expect}: ${what.replace(/\n/g, "\\n").slice(0, 90)}`, () => check(c));
	}
});

// ── what the table cannot say ───────────────────────────────────────────────────────────────────────────────────

describe("shell reader", () => {
	test("splits on operators, strips quotes and finds redirect targets", () => {
		expect(parseShell(`a b && c 'd e' "f g" ; h | i`).map((s) => s.words)).toEqual([["a", "b"], ["c", "d e", "f g"], ["h"], ["i"]]);
		expect(parseShell("echo hi 2>err.log >> out.log >| clob 2>&1 <in")).toEqual([{ words: ["echo", "hi"], writes: ["err.log", "out.log", "clob"] }]);
		expect(parseShell("echo a\\ b")[0].words).toEqual(["echo", "a b"]);
		expect(parseShell("echo $(git stash)")).toEqual([{ words: ["git", "stash"], writes: [] }, { words: ["echo", "$(git stash)"], writes: [] }]);
	});

	test("heredoc bodies are data, the command after them is read again", () => {
		const segs = parseShell("cat <<EOF > f.txt\ngit stash\nEOF\ngit push");
		expect(segs.map((s) => s.words)).toEqual([["cat"], ["git", "push"]]);
		expect(segs[0].writes).toEqual(["f.txt"]);
	});
});

describe("harness payloads", () => {
	test("Claude Code: Write, Edit, MultiEdit, NotebookEdit and Bash", () => {
		const tool = (tool_name: string, tool_input: unknown) => fromHook({ tool_name, tool_input, cwd: "/x" });
		expect(tool("Write", { file_path: "/a/b", content: "" })).toEqual({ kind: "write", paths: ["/a/b"] });
		expect(tool("Edit", { file_path: "/a/b" })).toEqual({ kind: "write", paths: ["/a/b"] });
		expect(tool("MultiEdit", { file_path: "/a/b", edits: [] })).toEqual({ kind: "write", paths: ["/a/b"] });
		expect(tool("NotebookEdit", { notebook_path: "/a/n.ipynb" })).toEqual({ kind: "write", paths: ["/a/n.ipynb"] });
		expect(tool("Bash", { command: "ls" })).toEqual({ kind: "bash", command: "ls" });
		expect(tool("Read", { file_path: "/a/b" })).toBeUndefined();
		expect(fromHook("not an object")).toBeUndefined();
	});

	test("Codex apply_patch lists every file of the patch, moves included", () => {
		const patch = "*** Begin Patch\n*** Add File: a.txt\n+x\n*** Update File: b/c.rs\n*** Move to: d/c.rs\n@@\n-x\n+y\n*** Delete File: e.rs\n*** End Patch";
		expect(fromHook({ tool_name: "apply_patch", tool_input: { command: patch } })).toEqual({ kind: "write", paths: ["a.txt", "b/c.rs", "d/c.rs", "e.rs"] });
	});

	test("omp: write, edit (path, paths, hashline headers) and bash with its cwd", () => {
		expect(fromOmp({ toolName: "write", input: { path: "/a/b", content: "" } })).toEqual({ kind: "write", paths: ["/a/b"] });
		expect(fromOmp({ toolName: "edit", input: { paths: ["/a/b", "/a/c"] } })).toEqual({ kind: "write", paths: ["/a/b", "/a/c"] });
		expect(fromOmp({ toolName: "edit", input: { input: "[/a/b.rs#1A2B]\nPUT 1.=1:\n+x" } })).toEqual({ kind: "write", paths: ["/a/b.rs"] });
		expect(fromOmp({ toolName: "bash", input: { command: "ls", cwd: "sub" } })).toEqual({ kind: "bash", command: "ls", cwd: "sub" });
		expect(fromOmp({ toolName: "read", input: { path: "/a" } })).toBeUndefined();
	});

	test("omp's debug launch is a command, its other actions and the github tool's reads are not", () => {
		expect(fromOmp({ toolName: "debug", input: { action: "launch", program: "git", args: ["push", "origin", "main"] } })).toEqual({ kind: "bash", command: "git push origin main", cwd: undefined });
		expect(fromOmp({ toolName: "debug", input: { action: "continue" } })).toBeUndefined();
		expect(fromOmp({ toolName: "eval", input: { language: "py", code: "print(1)" } })).toEqual({ kind: "eval", language: "py", code: "print(1)" });
		expect(fromOmp({ toolName: "github", input: { op: "pr_push", forceWithLease: true, branch: "feat/a" } })).toEqual({ kind: "bash", command: "git push --force-with-lease origin feat/a" });
		expect(fromOmp({ toolName: "github", input: { op: "repo_view" } })).toBeUndefined();
	});
});

describe("Windows path spellings", () => {
	test("Git Bash and Cygwin paths become Windows paths on Windows, and are left alone elsewhere", () => {
		expect(fromMsys("/c/Users/dev/atlas", true, "C:\\T")).toBe("C:\\Users\\dev\\atlas");
		expect(fromMsys("/cygdrive/d/a/atlas/x.rs", true, "C:\\T")).toBe("D:\\a\\atlas\\x.rs");
		expect(fromMsys("/c", true, "C:\\T")).toBe("C:\\");
		expect(fromMsys("/tmp/x.txt", true, join("C:", "T"))).toBe(join("C:", "T", "x.txt"));
		expect(fromMsys("/home/dev/x", true, "C:\\T")).toBe("/home/dev/x");
		expect(fromMsys("/c/Users/dev", false)).toBe("/c/Users/dev");
	});
});

describe("omp sessions", () => {
	const sessions = mkdtempSync(join(tmpdir(), "guard-sessions-"));

	test("a `task` subagent is its root session; other sessions and a user's fork are not", () => {
		const dir = join(sessions, "chain");
		const root = ompSession(dir, "sess-one");
		const sub = ompSession(dir, "sub-1", { parentSession: root.file, forkTrigger: "task" });
		const nested = ompSession(dir, "sub-2", { parentSession: sub.file, forkTrigger: "task" });
		for (const s of [root, sub, nested]) expect(rootSession(s.manager)).toBe("sess-one");
		const fork = ompSession(dir, "fork-1", { parentSession: root.file, forkTrigger: "fork" });
		expect(rootSession(fork.manager)).toBe("fork-1");
		expect(rootSession(ompSession(dir, "fork-0", { parentSession: root.file }).manager)).toBe("fork-0");
		// a fork's own subagent is the fork's, not the original session's
		expect(rootSession(ompSession(dir, "sub-f", { parentSession: fork.file, forkTrigger: "task" }).manager)).toBe("fork-1");
	});

	test("a parent session that cannot be read leaves a subagent with its own id", () => {
		const dir = join(sessions, "broken");
		const gone = ompSession(dir, "sub-gone", { parentSession: join(dir, "gone.jsonl"), forkTrigger: "task" });
		expect(rootSession(gone.manager)).toBe("sub-gone");
		writeFileSync(join(dir, "garbage.jsonl"), "not json\n");
		expect(rootSession(ompSession(dir, "sub-garbage", { parentSession: join(dir, "garbage.jsonl"), forkTrigger: "task" }).manager)).toBe("sub-garbage");
		const loop = ompSession(dir, "sub-loop", { parentSession: join(dir, "sub-loop.jsonl"), forkTrigger: "task" });
		expect(rootSession(loop.manager)).toBe("sub-loop");
		expect(rootSession({ getSessionId: () => "plain" })).toBe("plain");
		expect(rootSession(undefined)).toBeUndefined();
	});
});

describe("lock reasons, tool classification, override names", () => {
	const read = (rel: string) => JSON.parse(readFileSync(join(import.meta.dir, "..", rel), "utf8"));

	test("lockOwner reads the shared table of reasons", () => {
		const table: { reason: string; owner: string | null }[] = read("testdata/worktree-lock-reasons.json");
		expect(table.length).toBeGreaterThanOrEqual(9);
		for (const { reason, owner } of table) expect(lockOwner(reason) ?? null, JSON.stringify(reason)).toBe(owner);
	});

	test("every omp tool is decided or classified with a reason, and no classification is stale", () => {
		const tools: string[] = read("testdata/agent-tools.json").omp.tools;
		const decided = new Set<string>(OMP_DECIDED);
		expect(tools.filter((t) => !decided.has(t) && !Object.hasOwn(OMP_CLASSIFIED, t))).toEqual([]);
		expect(Object.keys(OMP_CLASSIFIED).filter((t) => !tools.includes(t) || decided.has(t))).toEqual([]);
		for (const reason of Object.values(OMP_CLASSIFIED)) expect(reason.length).toBeGreaterThanOrEqual(8);
		const sample: Record<string, unknown> = {
			bash: { command: "ls" },
			write: { path: "/a/b" },
			edit: { path: "/a/b" },
			ast_edit: { path: "/a/b" },
			notebook: { path: "/a/b" },
			eval: { language: "js", code: "1" },
			debug: { action: "launch", program: "x" },
			github: { op: "pr_push" },
			lsp: { action: "rename", file: "/a/b" },
		};
		for (const t of OMP_DECIDED) expect(fromOmp({ toolName: t, input: sample[t] }), t).toBeDefined();
		for (const t of Object.keys(OMP_CLASSIFIED)) expect(fromOmp({ toolName: t, input: { path: "/a", command: "ls", code: "1", program: "x", action: "launch", op: "pr_push" } }), t).toBeUndefined();
	});

	test("Claude Code and Codex: every listed tool is decided or classified, and the hook matchers send the decided ones to the guard", () => {
		const all = read("testdata/agent-tools.json");
		const claude = new Set<string>(CLAUDE_DECIDED);
		expect((all.claude.tools as string[]).filter((t) => !claude.has(t) && !Object.hasOwn(CLAUDE_CLASSIFIED, t))).toEqual([]);
		expect(Object.keys(CLAUDE_CLASSIFIED).filter((t) => !all.claude.tools.includes(t) || claude.has(t))).toEqual([]);
		const claudeMatcher: string[] = read(".claude/settings.json").hooks.PreToolUse[0].matcher.split("|");
		expect([...CLAUDE_DECIDED].filter((t) => !claudeMatcher.includes(t))).toEqual([]);
		const codexMatcher: string[] = read(".codex/hooks.json").hooks.PreToolUse[0].matcher.split("|");
		expect([...CODEX_DECIDED].filter((t) => !codexMatcher.includes(t))).toEqual([]);
		expect((all.codex.tools as string[]).filter((t) => !(CODEX_DECIDED as readonly string[]).includes(t))).toEqual([]);
		const input: Record<string, unknown> = { command: "ls", file_path: "/a/b", notebook_path: "/a/n" };
		for (const t of CLAUDE_DECIDED) expect(fromHook({ tool_name: t, tool_input: input }), t).toBeDefined();
		expect(fromHook({ tool_name: "apply_patch", tool_input: { command: "*** Add File: /a/b\n" } })).toBeDefined();
		expect(hookSession({ session_id: "abc", tool_name: "Bash" })).toBe("abc");
		expect(hookSession({})).toBeUndefined();
	});

	test("parseOverride returns the names it does not know, and the guard says so once per process", () => {
		expect(parseOverride("merge, pull ,all,write")).toEqual({ actions: new Set(["merge", "all", "write"]), unknown: ["pull"] });
		expect(parseOverride(undefined)).toEqual({ actions: new Set(), unknown: [] });
		const spy = spyOn(console, "error").mockImplementation(() => {});
		try {
			const env = { ATLAS_MAINTAINER_OK: "merge,bogus-action-x" };
			expect(realCtx(base, env).override).toEqual(new Set(["merge"]));
			realCtx(base, env);
			const said = spy.mock.calls.map((c) => String(c[0])).filter((s) => s.includes("bogus-action-x"));
			expect(said).toEqual(["ATLAS_MAINTAINER_OK: unknown action 'bogus-action-x' ignored; valid: write, push, force-push, merge, stash, delete, config, heavy, all"]);
		} finally {
			spy.mockRestore();
		}
	});
});

// #1460: what atlas.yaml declares heavy goes through the machine queue. The cases are the ones `atlas hook` answers.
describe("heavy commands", () => {
	const table = JSON.parse(readFileSync(join(import.meta.dir, "..", "testdata", "heavy-command-cases.json"), "utf8")) as {
		config: string;
		cases: { name: string; command: string; queued: string | null; dir?: string; env?: Record<string, string> }[];
	};
	const project = mkdtempSync(join(tmpdir(), "heavy-guard-"));
	writeFileSync(join(project, "atlas.yaml"), table.config);
	mkdirSync(join(project, "sub"));

	for (const c of table.cases) {
		test(c.name, () => {
			const v = decide({ kind: "bash", command: c.command }, realCtx(join(project, c.dir ?? ""), c.env ?? {}));
			if (c.queued === null) return expect(v).toEqual({ allow: true });
			expect(v.allow).toBe(false);
			if (!v.allow) expect(v.message.split("\n")[1]).toBe(`  ${c.queued}`);
		});
	}

	test("a project with no atlas.yaml is left alone", () => {
		expect(decide({ kind: "bash", command: "bun run check" }, realCtx(outside, {})).allow).toBe(true);
	});

	for (const lifted of ["heavy", "all"] as const) {
		test(`the maintainer's override of ${lifted} lets the direct run through`, () => {
			const call: Call = { kind: "bash", command: "bun run check" };
			const ctx = realCtx(project, {});
			expect(decide(call, ctx)).toMatchObject({ allow: false, action: "heavy" });
			expect(decide(call, { ...ctx, override: new Set([lifted]) })).toEqual({ allow: true });
		});
	}
});
