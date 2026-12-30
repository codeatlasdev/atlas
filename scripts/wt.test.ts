// `bun run wt:new` and `wt:done` against real git clones. 2026-12-21 a cleanup removed 29 worktrees in use (#1413):
// every way work can be lost has a refusal here.
import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { killedOn } from "./lib/signal-shim.ts";
import { folderName, humanOwner, processCwds, repositoryId } from "./lib/worktrees.ts";
import { adopt, create, done } from "./wt.ts";
import home from "../testdata/worktree-home.json";
import { type Fixture, fixture } from "./wt-fixture.ts";

const repos: Fixture[] = [];
afterAll(() => repos.forEach((r) => r.remove()));
const repo = () => repos[repos.push(fixture()) - 1]!;
// Without this machine's own grants (`atlas.maintainerOk` in the global git config): they would decide for the guard.
const as = (session: string, home: string) => ({ HOME: home, OMPCODE: "1", PI_SESSION_ID: session, GIT_CONFIG_GLOBAL: "/dev/null" });
const me = (r: Fixture) => as("s-mine", r.root);
/** A person's shell: no agent, no session. */
const owner = (r: Fixture) => ({ HOME: r.root, GIT_CONFIG_GLOBAL: "/dev/null" });
const SLOW = 60_000;

/** A worktree of this session on `branch` with one commit of its own. */
async function worked(branch: string) {
	const r = repo();
	const { dir, ready } = await create(r.main, branch, { env: me(r) });
	expect(ready).toBe(true);
	r.commit(dir, "b.txt", "work\n");
	return { ...r, dir };
}

describe("wt:new", () => {
	test("locks the new worktree for the session, and a second run changes nothing", async () => {
		const r = repo();
		const first = await create(r.main, "feat/x", { env: me(r) });
		expect(first.dir).toBe(join(r.root, ".atlas", "worktrees", "repo", "feat-x"));
		expect(r.git(r.main, "worktree", "list", "--porcelain")).toContain("locked owner=session:s-mine wt:new");
		const again = await create(r.main, "feat/x", { env: me(r) });
		expect(again.ready).toBe(true);
		expect(again.steps[0]!.status).toBe("skipped");
		// A push of the new branch must not go to main.
		expect(r.git(first.dir, "for-each-ref", "--format=%(upstream)", "refs/heads/feat/x")).toBe("");
	}, SLOW);

	test("--dry-run writes nothing", async () => {
		const r = repo();
		const plan = await create(r.main, "feat/x", { env: me(r), dry: true });
		expect(plan.steps.map((s) => s.status)).toEqual(["planned", "planned", "planned", "planned"]);
		expect(existsSync(plan.dir)).toBe(false);
		expect(r.git(r.main, "branch", "--list", "feat/x")).toBe("");
	}, SLOW);

	test("another session's worktree is not set up over", async () => {
		const r = repo();
		await create(r.main, "feat/x", { env: me(r) });
		const other = await create(r.main, "feat/x", { env: as("s-other", r.root) });
		expect(other.ready).toBe(false);
		expect(other.steps[0]!.detail).toContain("s-mine");
	}, SLOW);

	test("a folder that is taken gets the next name", async () => {
		const r = repo();
		const taken = join(r.root, ".atlas", "worktrees", "repo", "feat-x");
		mkdirSync(taken, { recursive: true });
		writeFileSync(join(taken, "someone.txt"), "x");
		const made = await create(r.main, "feat/x", { env: me(r) });
		expect(made.ready).toBe(true);
		expect(made.dir).toBe(`${taken}-2`);
	}, SLOW);

	test("a repository with the same folder name elsewhere gets a folder of its own", async () => {
		const a = repo();
		const b = repo();
		const env = as("s-mine", a.root);
		const first = await create(a.main, "feat/x", { env });
		const second = await create(b.main, "feat/x", { env });
		expect(first.dir).toBe(join(a.root, ".atlas", "worktrees", "repo", "feat-x"));
		const id = repositoryId(join(b.main, ".git"));
		expect(second.dir).toBe(join(a.root, ".atlas", "worktrees", `repo-${id}`, "feat-x"));
		// And it keeps that folder for its next one.
		expect((await create(b.main, "feat/y", { env })).dir).toBe(join(a.root, ".atlas", "worktrees", `repo-${id}`, "feat-y"));
	}, SLOW);

	test("the worktree folder of Atlas Desktop's settings is followed", async () => {
		const r = repo();
		mkdirSync(join(r.root, ".atlas", "desktop"), { recursive: true });
		writeFileSync(join(r.root, ".atlas", "desktop", "settings.json"), JSON.stringify({ workspaceDir: "~/trees" }));
		expect((await create(r.main, "feat/x", { env: me(r) })).dir).toBe(join(r.root, "trees", "repo", "feat-x"));
	}, SLOW);

	test("a volume without room is refused before anything is made", async () => {
		const r = repo();
		const out = await create(r.main, "feat/x", { env: me(r), free: () => 100 * 1024 ** 2 });
		expect(out.ready).toBe(false);
		expect(out.steps[0]!.detail).toContain("100 MB free");
		expect(existsSync(out.dir)).toBe(false);
		expect(r.git(r.main, "branch", "--list", "feat/x")).toBe("");
	}, SLOW);

	// Windows refuses these names with any extension; the Rust side reads the same list.
	test("a name Windows cannot make is changed", () => {
		for (const name of home.windowsReserved.reserved) expect(folderName(name)).toBe(`wt-${name}`);
		for (const name of home.windowsReserved.usable) expect(folderName(name)).toBe(name);
		expect(folderName('feat/a:b*c?"<d>|e\\f. ')).toBe("feat-a-b-c-d-e-f");
		for (const { gitDir, id } of home.repositoryIds) expect(repositoryId(gitDir)).toBe(id);
	});

	// APFS only: elsewhere the clone depends on the filesystem.
	test.skipIf(process.platform !== "darwin")("seeds target/ from a built worktree, but not from one cargo is building", async () => {
		const r = repo();
		mkdirSync(join(r.main, "target", "debug"), { recursive: true });
		writeFileSync(join(r.main, "target", "debug", "artifact"), "built");
		writeFileSync(join(r.main, "target", "debug", ".cargo-lock"), "");
		// The clone itself is `atlas work seed` (tested in atlas-core); this stands in for it.
		const atlas = join(r.main, "..", "atlas-stub");
		writeFileSync(atlas, '#!/bin/sh\ncp -R "$4/target" "$6/target" && echo \'{"seeded":["target"],"skipped":[]}\'\n', { mode: 0o755 });
		const env = { ...me(r), ATLAS_BIN: atlas };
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
		const old = await create(r.main, "feat/old", { env: { ...me(r), ATLAS_BIN: "false" } });
		expect(old.ready).toBe(true);
		expect(old.steps.at(-1)).toMatchObject({ id: "target", status: "skipped" });
		expect(existsSync(join(old.dir, "target"))).toBe(false);
	}, SLOW);
});

// The process list is lsof or /proc; Windows has neither, so there wt:done always refuses.
describe.skipIf(process.platform === "win32")("wt:done", () => {
	test("keeps a worktree with work that exists only there, and says which", async () => {
		const r = await worked("feat/x");
		expect((await done(r.main, "feat/x", { env: me(r) })).reasons.join()).toContain("1 commit(s) neither pushed nor on main");
		r.git(r.dir, "push", "-q", "origin", "feat/x");
		writeFileSync(join(r.dir, "new.txt"), "untracked\n");
		expect((await done(r.main, "feat/x", { env: me(r) })).reasons.join()).toContain("uncommitted or untracked");
		rmSync(join(r.dir, "new.txt"));
		writeFileSync(join(r.dir, ".env"), "SECRET=1\n");
		mkdirSync(join(r.dir, "node_modules"));
		writeFileSync(join(r.dir, "node_modules", "dep.js"), "");
		mkdirSync(join(r.dir, ".atlas"));
		writeFileSync(join(r.dir, ".atlas", "settings.json"), "{}\n"); // written by hand, per project
		const kept = await done(r.main, "feat/x", { env: me(r) });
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
		const kept = await done(r.main, "feat/x", { env: me(r) });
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
			expect((await done(r.main, "feat/x", { env: me(r) })).reasons.join()).toContain(`pid ${inside}`);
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
		const other = await done(r.main, "feat/x", { env: as("s-other", r.root) });
		expect(other.removed).toBe(false);
		expect(other.reasons.join()).toContain("owned by session:s-mine");
		expect(r.git(r.main, "worktree", "list", "--porcelain")).toContain("locked owner=session:s-mine");
	}, SLOW);

	test("removes it once squash-merged and the remote branch is gone, and keeps the branch", async () => {
		const r = await worked("feat/x");
		r.commit(r.main, "b.txt", "work\n"); // the squash of feat/x
		r.commit(r.main, "c.txt", "later\n");
		r.git(r.main, "push", "-q", "origin", "main");
		const dry = await done(r.main, "feat/x", { env: me(r), dry: true });
		expect([dry.removed, dry.reasons, existsSync(r.dir)]).toEqual([false, [], true]);
		const out = await done(r.main, "feat/x", { env: me(r) });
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

describe.skipIf(process.platform === "win32")("wt adopt", () => {
	/** `git worktree add` outside the home, as agents did before. */
	function outside(r: Fixture, name: string, lock?: string): string {
		const dir = join(r.root, `repo-wt-${name}`);
		r.git(r.main, "worktree", "add", "-q", ...(lock === undefined ? [] : ["--lock", "--reason", lock]), "-b", name, dir, "origin/main");
		return dir;
	}
	const at = (r: Fixture, name: string) => join(r.root, ".atlas", "worktrees", "repo", name);
	const of = (out: Awaited<ReturnType<typeof adopt>>, dir: string) => out.worktrees.find((w) => w.path === dir)!;
	const DEAD = "11111111-2222-7333-8444-555555555555";
	const LIVE = "99999999-2222-7333-8444-555555555555";
	/** The transcript omp keeps for a session, which it holds open while it runs. */
	function transcript(r: Fixture, id: string): string {
		const dir = join(r.root, ".omp", "agent", "sessions", "-repo");
		mkdirSync(dir, { recursive: true });
		const file = join(dir, `2026-01-01T00-00-00-000Z_${id}.jsonl`);
		writeFileSync(file, "{}\n");
		utimesSync(file, new Date(0), new Date(0));
		return file;
	}

	test("--dry-run lists every worktree outside the home with what stops it, and moves nothing", async () => {
		const r = repo();
		const free = outside(r, "free");
		const locked = outside(r, "locked", "mine, hands off");
		const busy = outside(r, "busy");
		await create(r.main, "feat/home", { env: owner(r) });
		const inside = Number(Bun.spawnSync(["sh", "-c", "sleep 30 >/dev/null 2>&1 & echo $!"], { cwd: busy }).stdout.toString());
		try {
			const out = await adopt(r.main, { env: owner(r), dry: true });
			expect(out.worktrees.map((w) => w.path).sort()).toEqual([busy, free, locked]);
			expect(of(out, free)).toMatchObject({ to: at(r, "free"), moved: false, reasons: [] });
			expect(of(out, locked).reasons.join()).toContain("mine, hands off");
			expect(of(out, busy).reasons.join()).toContain(`pid ${inside}`);
			expect(existsSync(free)).toBe(true);
		} finally {
			process.kill(inside);
		}
	}, SLOW);

	test("moves what is free or the caller's own, and leaves somebody else's and one with a process inside", async () => {
		const r = repo();
		const free = outside(r, "free");
		const own = outside(r, "own", `${humanOwner()} wt:new`);
		const locked = outside(r, "locked", `owner=session:${DEAD}`);
		transcript(r, DEAD);
		const busy = outside(r, "busy");
		writeFileSync(join(free, "new.txt"), "untracked\n");
		mkdirSync(at(r, "free"), { recursive: true });
		writeFileSync(join(at(r, "free"), "taken"), "x");
		const inside = Number(Bun.spawnSync(["sh", "-c", "sleep 30 >/dev/null 2>&1 & echo $!"], { cwd: busy }).stdout.toString());
		try {
			const out = await adopt(r.main, { env: owner(r) });
			expect(of(out, free)).toMatchObject({ to: at(r, "free-2"), moved: true });
			expect(of(out, own)).toMatchObject({ to: at(r, "own"), moved: true });
			expect(r.git(r.main, "worktree", "list", "--porcelain")).toContain(`locked ${humanOwner()} wt:new`);
			expect(existsSync(join(at(r, "free-2"), "new.txt"))).toBe(true);
			expect(r.git(at(r, "free-2"), "rev-parse", "--abbrev-ref", "HEAD")).toBe("free");
			expect([existsSync(free), existsSync(locked), existsSync(busy)]).toEqual([false, true, true]);
		} finally {
			process.kill(inside);
		}
	}, SLOW);

	test("--dead-sessions moves the locked ones of sessions proven dead, keeping the lock", async () => {
		const r = repo();
		const dead = outside(r, "dead", `owner=session:${DEAD} wt:new`);
		const live = outside(r, "live", `owner=session:${LIVE}`);
		const unknown = outside(r, "unknown", "owner=session:main");
		const person = outside(r, "person", "keep");
		transcript(r, DEAD);
		const held = transcript(r, LIVE);
		const session = Bun.spawn(["sh", "-c", `exec 3<"${held}"; echo held; exec sleep 30`], { stdout: "pipe" });
		await session.stdout.getReader().read();
		try {
			const out = await adopt(r.main, { env: owner(r), deadSessions: true });
			expect(of(out, dead)).toMatchObject({ moved: true, reasons: [] });
			expect(r.git(r.main, "worktree", "list", "--porcelain")).toContain(`worktree ${at(r, "dead")}\n`);
			expect(r.git(r.main, "worktree", "list", "--porcelain")).toContain(`locked owner=session:${DEAD} wt:new`);
			expect(of(out, live).reasons.join()).toContain("is running");
			expect(of(out, unknown).reasons.join()).toContain("cannot tell");
			expect(of(out, person).reasons.join()).toContain("keep");
			expect([live, unknown, person].every((d) => existsSync(d))).toBe(true);
		} finally {
			session.kill();
			await session.exited;
		}
	}, SLOW);

	// `git worktree move` renames, which cannot cross volumes.
	test("a worktree on another volume stays, and says why", async () => {
		const r = repo();
		const far = outside(r, "far");
		const out = await adopt(r.main, { env: owner(r), device: (p) => (p === far ? 1 : 2) });
		expect(of(out, far).reasons.join()).toContain("another volume");
		expect(existsSync(far)).toBe(true);
	}, SLOW);
});
