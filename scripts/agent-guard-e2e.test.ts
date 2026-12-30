import { describe, expect, test } from "bun:test";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import agentGuard from "../.omp/extensions/agent-guard";
import { GIT_ENV, git, makeRepo, ompSession, runChild } from "./lib/agent-guard/fixture";
// The developer's global git config may grant actions on this machine; these runs judge the rules without it.
process.env.GIT_CONFIG_GLOBAL = "/dev/null";

// End to end: the real entry points, driven the way the harnesses and git drive them. `ATLAS_BIN=<built atlas>` runs the
// same calls through `atlas hook` too.
const entry = join(import.meta.dir, "agent-guard.ts");
const hooksDir = join(import.meta.dir, "git-hooks");
const r = makeRepo();
// The repository's own level, which its TypeScript guard always has and `atlas hook` reads from atlas.yaml.
writeFileSync(join(r.main, "atlas.yaml"), "agents:\n  guard: strict\n");
const atlas = process.env.ATLAS_BIN;
const SCRIPT = "the repository's script";
const BINARY = "atlas hook";
const entries = atlas ? [SCRIPT, BINARY] : [SCRIPT];

/** What Claude Code writes on the hook's stdin for a PreToolUse event. */
function claudeHook(via: string, tool_name: string, tool_input: unknown, env: Record<string, string> = {}, session = "s") {
	const payload = { session_id: session, transcript_path: "/x", cwd: r.a, permission_mode: "default", hook_event_name: "PreToolUse", tool_name, tool_input, tool_use_id: "t" };
	const command = via === BINARY ? [atlas as string, "hook", "claude-code", "guard"] : [process.execPath, entry, "hook"];
	const p = runChild(command, { cwd: r.a, stdin: new TextEncoder().encode(JSON.stringify(payload)), env: { ...process.env, ATLAS_MAINTAINER_OK: "", ...env } });
	const res = { code: p.exitCode, stderr: p.stderr.toString(), stdout: p.stdout.toString() };
	if (via !== BINARY || !res.stdout) return res;
	// `atlas hook` answers in the harness's JSON with exit 0; read it as the refusal it is.
	const out: { hookSpecificOutput: { permissionDecision: string; permissionDecisionReason: string } } = JSON.parse(res.stdout);
	expect(out.hookSpecificOutput.permissionDecision).toBe("deny");
	return { code: 2, stderr: out.hookSpecificOutput.permissionDecisionReason, stdout: "" };
}

// A child that ended by a signal has no exit code. Under load the hook child of this file once came back as `code: null`
// (#1366): that is the runtime dying, not the guard's verdict, and the test said only "Received: null". Windows has no signals
// (a killed child there has an exit code): nothing to report.
const signalTest = process.platform === "win32" ? test.skip : test;
signalTest("a child that ends by a signal is reported with its signal and its stderr, never as an exit code", () => {
	expect(() => runChild(["sh", "-c", "echo before dying >&2; kill -9 $$"], {})).toThrow(/SIGKILL.*before dying/s);
	expect(runChild(["sh", "-c", "exit 2"], {}).exitCode).toBe(2);
});

// The worktree rules read the session from the harness: Claude Code and Codex put `session_id` in the payload. The path
// is nowhere near a scratch dir, and `git worktree add` decides before git runs, so nothing has to exist there.
const addCmd = (session: string) => `git -C ${r.main} worktree add --lock --reason "owner=session:${session} guard" -b feat/c /guard-e2e-no-such-dir/c`;

describe.each(entries)("%s", (via) => {
	test("Claude Code hook: a Write into the main checkout is refused and tells the agent where to write", () => {
		const res = claudeHook(via, "Write", { file_path: join(r.main, "crates", "x.rs"), content: "fn main() {}" });
		expect(res.code).toBe(2);
		expect(res.stderr).toContain(`refused: ${join(r.main, "crates", "x.rs")} is in the main checkout`);
		expect(res.stderr).toContain(`use the absolute path under your worktree: ${join(r.a, "crates", "x.rs")}`);
	});

	test("Claude Code hook: the same Write inside the worktree exits 0 with no output", () => {
		const res = claudeHook(via, "Write", { file_path: join(r.a, "crates", "x.rs"), content: "fn main() {}" });
		expect(res).toEqual({ code: 0, stderr: "", stdout: "" });
	});

	test("Claude Code hook: Bash commands are judged, other tools are not", () => {
		expect(claudeHook(via, "Bash", { command: "git push origin HEAD:main" }).code).toBe(2);
		expect(claudeHook(via, "Bash", { command: "gh pr merge 5 --squash" }).code).toBe(2);
		expect(claudeHook(via, "Bash", { command: "git stash" }).stderr).toContain("shared by every worktree");
		expect(claudeHook(via, "Bash", { command: "git push -u origin feat/a" }).code).toBe(0);
		expect(claudeHook(via, "Edit", { file_path: join(r.main, "x"), old_string: "a", new_string: "b" }).code).toBe(2);
		expect(claudeHook(via, "Read", { file_path: join(r.main, "x") }).code).toBe(0);
	});

	test("Claude Code hook: a worktree is created locked by this session, and only then", () => {
		expect(claudeHook(via, "Bash", { command: addCmd("abc") }, {}, "abc").code).toBe(0);
		const other = claudeHook(via, "Bash", { command: addCmd("abc") }, {}, "xyz");
		expect(other.code).toBe(2);
		expect(other.stderr).toContain('git worktree add --lock --reason "owner=session:xyz <short-name>"');
		expect(claudeHook(via, "PowerShell", { command: "git push origin main" }).code).toBe(2);
	});

	test("Codex hook: an apply_patch that touches the main checkout is refused", () => {
		const patch = `*** Begin Patch\n*** Update File: ${join(r.main, "README.md")}\n@@\n-a\n+b\n*** End Patch`;
		expect(claudeHook(via, "apply_patch", { command: patch }).code).toBe(2);
		expect(claudeHook(via, "apply_patch", { command: patch.replace(r.main, r.a) }).code).toBe(0);
	});

	test("hook: the maintainer's environment lifts the rule", () => {
		expect(claudeHook(via, "Bash", { command: "git push origin main" }, { ATLAS_MAINTAINER_OK: "push" }).code).toBe(0);
	});

	test("hook: garbage on stdin is no opinion, not a crash", () => {
		const command = via === BINARY ? [atlas as string, "hook", "claude-code", "guard"] : [process.execPath, entry, "hook"];
		expect(runChild(command, { cwd: r.a, stdin: new TextEncoder().encode("not json") }).exitCode).toBe(0);
	});
});

test("hook: --json reports the verdict", () => {
	const payload = JSON.stringify({ cwd: r.a, tool_name: "Bash", tool_input: { command: "git stash" } });
	const p = runChild([process.execPath, entry, "hook", "--json"], { cwd: r.a, stdin: new TextEncoder().encode(payload), env: { ...process.env, ATLAS_MAINTAINER_OK: "" } });
	expect(p.exitCode).toBe(2);
	expect(JSON.parse(p.stdout.toString())).toMatchObject({ allow: false, action: "stash" });
});

test.skipIf(!atlas)("atlas hook omp guard: a tool_call is refused with its reason, a read is not", () => {
	const ask = (toolName: string, input: unknown) =>
		runChild([atlas as string, "hook", "omp", "guard"], { cwd: r.a, stdin: new TextEncoder().encode(JSON.stringify({ toolName, input, cwd: r.a })), env: { ...process.env, ATLAS_MAINTAINER_OK: "" } }).stdout.toString();
	expect(JSON.parse(ask("write", { path: join(r.main, "x.rs") }))).toMatchObject({ block: true, reason: expect.stringContaining("is in the main checkout") });
	expect(ask("read", { path: join(r.main, "x.rs") })).toBe("");
});

test("omp extension: tool_call is blocked with the same message, allowed otherwise", async () => {
	let handler: ((e: unknown, c: { cwd?: string }) => Promise<unknown>) | undefined;
	agentGuard({ on: (_event, h) => void (handler = h) });
	const call = (e: unknown) => (handler as NonNullable<typeof handler>)(e, { cwd: r.a });
	expect(await call({ toolName: "write", input: { path: join(r.main, "x.rs"), content: "" } })).toMatchObject({ block: true, reason: expect.stringContaining("is in the main checkout") });
	expect(await call({ toolName: "bash", input: { command: "git stash pop" } })).toMatchObject({ block: true });
	expect(await call({ toolName: "write", input: { path: join(r.a, "x.rs"), content: "" } })).toBeUndefined();
	expect(await call({ toolName: "read", input: { path: join(r.main, "x.rs") } })).toBeUndefined();
});

test("omp extension: eval cells are decided, and the session id comes from sessionManager", async () => {
	let handler: ((e: unknown, c: unknown) => Promise<unknown>) | undefined;
	agentGuard({ on: (_event, h) => void (handler = h as typeof handler) });
	const call = (e: unknown, session: string) => (handler as NonNullable<typeof handler>)(e, { cwd: r.a, sessionManager: { getSessionId: () => session } });
	expect(await call({ toolName: "eval", input: { language: "py", code: 'import os\nos.system("git stash")' } }, "abc")).toMatchObject({ block: true, reason: expect.stringContaining("shared by every worktree") });
	expect(await call({ toolName: "eval", input: { language: "js", code: "console.log(1 + 1)" } }, "abc")).toBeUndefined();
	expect(await call({ toolName: "bash", input: { command: addCmd("abc") } }, "abc")).toBeUndefined();
	expect(await call({ toolName: "bash", input: { command: addCmd("abc") } }, "xyz")).toMatchObject({ block: true });
});

test("omp extension: a task subagent acts as its root session, a user's fork does not", async () => {
	let handler: ((e: unknown, c: unknown) => Promise<unknown>) | undefined;
	agentGuard({ on: (_event, h) => void (handler = h as typeof handler) });
	const root = ompSession(join(r.base, "sessions"), "root-id");
	const call = (sessionManager: unknown) => (handler as NonNullable<typeof handler>)({ toolName: "bash", input: { command: addCmd("root-id") } }, { cwd: r.a, sessionManager });
	const sub = ompSession(join(r.base, "sessions"), "sub-id", { parentSession: root.file, forkTrigger: "task" });
	expect(await call(sub.manager)).toBeUndefined();
	const fork = ompSession(join(r.base, "sessions"), "fork-id", { parentSession: root.file, forkTrigger: "fork" });
	expect(await call(fork.manager)).toMatchObject({ block: true, reason: expect.stringContaining("owner=session:fork-id") });
});

// The git-level backstop, with real git and a real remote.
const gitDescribe = process.platform === "win32" ? describe.skip : describe;

gitDescribe.each(entries)("pre-push hook (%s)", (via) => {
	test("refuses main, release/*, force-push and deletes through real git; feature pushes pass", () => {
		// Each entry has its own remote, worktree and hooks folder.
		const binary = via === BINARY;
		const remote = join(r.base, `origin-${entries.indexOf(via)}.git`);
		const at = binary ? r.b : r.a;
		const branch = binary ? "feat/b" : "feat/a";
		let hooks = hooksDir;
		if (binary) {
			hooks = join(r.base, "atlas-hooks");
			mkdirSync(hooks, { recursive: true });
			writeFileSync(join(hooks, "pre-push"), `#!/bin/sh\nexec "${atlas}" hook git pre-push "$@"\n`, { mode: 0o755 });
		}
		mkdirSync(remote);
		git(remote, "init", "-q", "--bare", "-b", "main");
		git(r.main, "config", "remote.origin.url", remote);
		git(r.main, "config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*");
		git(r.main, "config", "core.hooksPath", hooks);
		const push = (args: string[], env: Record<string, string> = {}) => {
			const p = runChild(["git", "push", ...args], { cwd: at, env: { ...process.env, ...GIT_ENV, ATLAS_MAINTAINER_OK: "", ...env } });
			return { code: p.exitCode, stderr: p.stderr.toString() };
		};

		const toMain = push(["origin", "HEAD:main"]);
		expect(toMain.code).not.toBe(0);
		expect(toMain.stderr).toContain("refused: push to main");
		expect(push(["origin", "HEAD:release/1.5"]).code).not.toBe(0);

		expect(push(["-u", "origin", branch]).code).toBe(0);

		// Rewrite the pushed commit: a force-push.
		writeFileSync(join(at, "f.txt"), "1");
		git(at, "add", "f.txt");
		git(at, "commit", "-q", "-m", "one");
		expect(push(["origin", branch]).code).toBe(0);
		git(at, "commit", "-q", "--amend", "-m", "one, rewritten");
		const forced = push(["--force", "origin", branch]);
		expect(forced.code).not.toBe(0);
		expect(forced.stderr).toContain("force-push");
		expect(push(["--force", "origin", branch], { ATLAS_MAINTAINER_OK: "force-push" }).code).toBe(0);

		const del = push(["origin", "--delete", branch]);
		expect(del.code).not.toBe(0);
		expect(del.stderr).toContain("deleting");
		expect(push(["origin", "--delete", branch], { ATLAS_MAINTAINER_OK: "delete" }).code).toBe(0);

		expect(push(["origin", "HEAD:main"], { ATLAS_MAINTAINER_OK: "push" }).code).toBe(0);
	});
});
