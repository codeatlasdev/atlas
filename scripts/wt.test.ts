// `bun run wt:new` and `wt:done` against real git clones. 2026-12-21 a cleanup removed 29 worktrees in use (#1413):
// every way work can be lost has a refusal here.
import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { killedOn } from "./lib/signal-shim.ts";
import { processCwds } from "./lib/worktrees.ts";
import { create, done } from "./wt.ts";
import { type Fixture, fixture } from "./wt-fixture.ts";

const repos: Fixture[] = [];
afterAll(() => repos.forEach((r) => r.remove()));
const repo = () => repos[repos.push(fixture()) - 1]!;
// Without this machine's own grants (`atlas.maintainerOk` in the global git config): they would decide for the guard.
const as = (session: string) => ({ HOME: process.env.HOME, OMPCODE: "1", PI_SESSION_ID: session, GIT_CONFIG_GLOBAL: "/dev/null" });
const me = as("s-mine");
const SLOW = 60_000;

/** A worktree of this session on `branch` with one commit of its own. */
async function worked(branch: string) {
	const r = repo();
	const { dir, ready } = await create(r.main, branch, { env: me });
	expect(ready).toBe(true);
	r.commit(dir, "b.txt", "work\n");
	return { ...r, dir };
}

describe("wt:new", () => {
	test("locks the new worktree for the session, and a second run changes nothing", async () => {
		const r = repo();
		const first = await create(r.main, "feat/x", { env: me });
		expect(first.dir).toBe(`${r.main}-wt-feat-x`);
		expect(r.git(r.main, "worktree", "list", "--porcelain")).toContain("locked owner=session:s-mine wt:new");
		const again = await create(r.main, "feat/x", { env: me });
		expect(again.ready).toBe(true);
		expect(again.steps[0]!.status).toBe("skipped");
		// A push of the new branch must not go to main.
		expect(r.git(first.dir, "for-each-ref", "--format=%(upstream)", "refs/heads/feat/x")).toBe("");
	}, SLOW);

	test("--dry-run writes nothing", async () => {
		const r = repo();
		const plan = await create(r.main, "feat/x", { env: me, dry: true });
		expect(plan.steps.map((s) => s.status)).toEqual(["planned", "planned", "planned", "planned"]);
		expect(existsSync(plan.dir)).toBe(false);
		expect(r.git(r.main, "branch", "--list", "feat/x")).toBe("");
	}, SLOW);

	test("another session's worktree is not set up over", async () => {
		const r = repo();
		await create(r.main, "feat/x", { env: me });
		const other = await create(r.main, "feat/x", { env: as("s-other") });
		expect(other.ready).toBe(false);
		expect(other.steps[0]!.detail).toContain("s-mine");
	}, SLOW);

	// APFS only: elsewhere the clone depends on the filesystem.
	test.skipIf(process.platform !== "darwin")("seeds target/ from a built worktree, but not from one cargo is building", async () => {
		const r = repo();
		mkdirSync(join(r.main, "target", "debug"), { recursive: true });
		writeFileSync(join(r.main, "target", "debug", "artifact"), "built");
		writeFileSync(join(r.main, "target", "debug", ".cargo-lock"), "");
		// The clone itself is `atlas wt seed` (tested in atlas-core); this stands in for it.
		const atlas = join(r.main, "..", "atlas-stub");
		writeFileSync(atlas, '#!/bin/sh\ncp -R "$4/target" "$6/target" && echo \'{"seeded":["target"],"skipped":[]}\'\n', { mode: 0o755 });
		const env = { ...me, ATLAS_BIN: atlas };
		const holder = Bun.spawn(["sh", "-c", `exec 3<"${join(r.main, "target", "debug", ".cargo-lock")}"; echo held; exec sleep 30`], { stdout: "pipe" });
		await holder.stdout.getReader().read();
		try {
			const busy = await create(r.main, "feat/busy", { env });
			expect(existsSync(join(busy.dir, "target"))).toBe(false);
		} finally {
			holder.kill();
			await holder.exited;
		}
		const free = await create(r.main, "feat/free", { env });
		expect(existsSync(join(free.dir, "target", "debug", "artifact"))).toBe(true);
		// An atlas from before `wt seed`: the worktree is still ready, cold, and says why.
		const old = await create(r.main, "feat/old", { env: { ...me, ATLAS_BIN: "false" } });
		expect(old.ready).toBe(true);
		expect(old.steps.at(-1)).toMatchObject({ id: "target", status: "skipped" });
		expect(existsSync(join(old.dir, "target"))).toBe(false);
	}, SLOW);
});

// The process list is lsof or /proc; Windows has neither, so there wt:done always refuses.
describe.skipIf(process.platform === "win32")("wt:done", () => {
	test("keeps a worktree with work that exists only there, and says which", async () => {
		const r = await worked("feat/x");
		expect((await done(r.main, "feat/x", { env: me })).reasons.join()).toContain("1 commit(s) neither pushed nor on main");
		r.git(r.dir, "push", "-q", "origin", "feat/x");
		writeFileSync(join(r.dir, "new.txt"), "untracked\n");
		expect((await done(r.main, "feat/x", { env: me })).reasons.join()).toContain("uncommitted or untracked");
		rmSync(join(r.dir, "new.txt"));
		writeFileSync(join(r.dir, ".env"), "SECRET=1\n");
		mkdirSync(join(r.dir, "node_modules"));
		writeFileSync(join(r.dir, "node_modules", "dep.js"), "");
		mkdirSync(join(r.dir, ".atlas"));
		writeFileSync(join(r.dir, ".atlas", "settings.json"), "{}\n"); // written by hand, per project
		const kept = await done(r.main, "feat/x", { env: me });
		expect(kept.reasons).toEqual([expect.stringMatching(/\.atlas\/.*\.env|\.env.*\.atlas\//)]);
		expect(kept.reasons[0]).not.toContain("node_modules");
		expect(existsSync(r.dir)).toBe(true);
	}, SLOW);

	// An agent keeps a second checkout in its own target/ (to run old code): ignored there, so git would delete it too.
	test("keeps a worktree that holds another worktree in an ignored directory", async () => {
		const r = await worked("feat/x");
		r.git(r.dir, "push", "-q", "origin", "feat/x");
		const inner = join(r.dir, "target", "old");
		r.git(r.dir, "worktree", "add", "-q", "--detach", inner, "origin/main");
		writeFileSync(join(inner, "only-here.txt"), "work\n");
		const kept = await done(r.main, "feat/x", { env: me });
		expect(existsSync(join(inner, "only-here.txt"))).toBe(true);
		expect(kept.removed).toBe(false);
		expect(kept.reasons.join()).toContain(inner);
	}, SLOW);

	test("keeps a worktree a process is in", async () => {
		const r = await worked("feat/x");
		r.git(r.dir, "push", "-q", "origin", "feat/x");
		// Somebody else's process: its parent has exited, so it is not one of this command's own.
		const inside = Number(Bun.spawnSync(["sh", "-c", "sleep 30 >/dev/null 2>&1 & echo $!"], { cwd: r.dir }).stdout.toString());
		try {
			expect((await done(r.main, "feat/x", { env: me })).reasons.join()).toContain(`pid ${inside}`);
		} finally {
			process.kill(inside);
		}
	}, SLOW);

	// The first run on a real clone kept a worktree for "1 process inside": the `git -C` this command had just started.
	test("the command's own child processes are not holders", async () => {
		const r = await worked("feat/x");
		const child = Bun.spawn(["sleep", "30"], { cwd: r.dir });
		try {
			const listed = await processCwds();
			expect(typeof listed).not.toBe("string");
			expect((listed as { pid: number }[]).map((p) => p.pid)).not.toContain(child.pid);
		} finally {
			child.kill();
			await child.exited;
		}
	}, SLOW);

	test("the agent guard decides: another session cannot remove it, and it stays locked", async () => {
		const r = await worked("feat/x");
		r.git(r.dir, "push", "-q", "origin", "feat/x");
		const other = await done(r.main, "feat/x", { env: as("s-other") });
		expect(other.removed).toBe(false);
		expect(other.reasons.join()).toContain("owned by session:s-mine");
		expect(r.git(r.main, "worktree", "list", "--porcelain")).toContain("locked owner=session:s-mine");
	}, SLOW);

	test("removes it once squash-merged and the remote branch is gone, and keeps the branch", async () => {
		const r = await worked("feat/x");
		r.commit(r.main, "b.txt", "work\n"); // the squash of feat/x
		r.commit(r.main, "c.txt", "later\n");
		r.git(r.main, "push", "-q", "origin", "main");
		const dry = await done(r.main, "feat/x", { env: me, dry: true });
		expect([dry.removed, dry.reasons, existsSync(r.dir)]).toEqual([false, [], true]);
		const out = await done(r.main, "feat/x", { env: me });
		expect(out.reasons).toEqual([]);
		expect(out.removed).toBe(true);
		expect(existsSync(r.dir)).toBe(false);
		expect(r.git(r.main, "branch", "--list", "feat/x")).toContain("feat/x");
	}, SLOW);
});

// `wt:done` deletes a worktree only when the listing shows no process inside: half a listing is no listing.
test.skipIf(process.platform !== "darwin")("a process listing cut short by a signal is reported, not used", () => {
	const dir = mkdtempSync(join(tmpdir(), "lsof-"));
	try {
		const PATH = killedOn(dir, "lsof", "-d", "printf 'p1\\nR0\\nn/\\n'", "TERM");
		const code = `const { processCwds } = await import(${JSON.stringify(join(import.meta.dir, "lib/worktrees.ts"))}); console.log(typeof (await processCwds()))`;
		const r = Bun.spawnSync([process.execPath, "-e", code], { env: { ...process.env, PATH } });
		expect(r.stdout.toString().trim()).toBe("string");
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
});
