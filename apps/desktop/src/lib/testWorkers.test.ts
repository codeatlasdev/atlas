// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { preflightProblem, queueWith, smallRun, workers, WORKER_MB } from "../../scripts/testWorkers.ts";

const GB = 1024;

// The incident: `bun test --parallel` started 12 workers of ~1.2 GB on a 12-core 24 GB laptop, and two suites at once
// froze it. In the queue (3 slots: 4 cores each) a run takes its share of cores and of memory, whichever is less.
test("in the heavy queue a run takes its share of the cores and of the memory, never the whole machine", () => {
	const queued = { ATLAS_HEAVY_JOB: "1", ATLAS_HEAVY_WORKERS: "4" };
	expect(workers(queued, 12, 24 * GB)).toBe(4);
	// Memory is the tighter bound: 4/12 of 8 GB holds 2 workers.
	expect(workers(queued, 12, 8 * GB)).toBe(2);
	// Three such runs at once stay under the memory the machine has.
	expect(3 * workers(queued, 12, 24 * GB) * WORKER_MB).toBeLessThan(24 * GB);
	// An older atlas sets only CARGO_BUILD_JOBS, the same share.
	expect(workers({ ATLAS_HEAVY_JOB: "1", CARGO_BUILD_JOBS: "4" }, 12, 24 * GB)).toBe(4);
});

test("without the queue (a CI runner) a run takes the cores and 40% of the memory; one worker at least; a set count wins", () => {
	// GitHub's 4-core 16 GB runner: what `--parallel` gave before.
	expect(workers({}, 4, 16 * GB)).toBe(4);
	// The laptop without atlas: 7 workers (9.1 GB), not 12 (15.6 GB).
	expect(workers({}, 12, 24 * GB)).toBe(7);
	expect(workers({}, 8, 1 * GB)).toBe(1);
	expect(workers({ ATLAS_TEST_WORKERS: "3", ATLAS_HEAVY_WORKERS: "8" }, 12, 24 * GB)).toBe(3);
	expect(workers({ ATLAS_TEST_WORKERS: "zero" }, 4, 16 * GB)).toBe(4);
});

test("a run queues itself wherever atlas is, agents included, never on a GitHub runner and never inside a heavy job", () => {
	const which = (b) => (b === "atlas" ? "/u/.atlas/bin/atlas" : null);
	expect(queueWith({}, which)).toBe("/u/.atlas/bin/atlas");
	// Coding agents set CI=true in their shells (an agent's suite is what piled up): it still queues.
	expect(queueWith({ CI: "true" }, which)).toBe("/u/.atlas/bin/atlas");
	expect(queueWith({ GITHUB_ACTIONS: "true" }, which)).toBeNull();
	expect(queueWith({ ATLAS_HEAVY_JOB: "1" }, which)).toBeNull();
	expect(queueWith({}, () => null)).toBeNull();
});

// Seen in wave 3 of 1.5.0-alpha.32: a run in a fresh worktree waited 25 minutes in the heavy queue, then died on the
// missing generated icons. The check runs before the queue: a checkout that cannot run tests never takes a slot.
test("a checkout without its generated icons fails at once with the command to run, without queueing", async () => {
	const { mkdtempSync, mkdirSync, copyFileSync, writeFileSync, chmodSync, existsSync } =
		await import("node:fs");
	const { join } = await import("node:path");
	const { tmpdir } = await import("node:os");
	const root = mkdtempSync(join(tmpdir(), "desktop-preflight-"));
	const scripts = join(root, "scripts");
	mkdirSync(scripts);
	for (const f of ["test.ts", "testWorkers.ts"])
		copyFileSync(join(import.meta.dir, "../../scripts", f), join(scripts, f));
	mkdirSync(join(root, "node_modules/@inlang/paraglide-js"), { recursive: true });
	writeFileSync(join(root, "node_modules/@inlang/paraglide-js/package.json"), "{}");
	// A stand-in `atlas` that records being asked to queue.
	const bin = join(root, "bin");
	mkdirSync(bin);
	const marker = join(root, "queued");
	writeFileSync(join(bin, "atlas"), `#!/bin/sh\ntouch ${marker}\n`);
	chmodSync(join(bin, "atlas"), 0o755);
	const env = { ...process.env, PATH: `${bin}:${process.env.PATH}`, GITHUB_ACTIONS: "", ATLAS_HEAVY_JOB: "" };
	const p = Bun.spawnSync([process.execPath, join(scripts, "test.ts")], { env, stderr: "pipe" });
	expect(p.exitCode).toBe(1);
	expect(p.stderr.toString()).toContain("bun run --cwd apps/desktop icons");
	expect(existsSync(marker)).toBe(false);
	expect(preflightProblem(() => true)).toBeNull();
});

// Seen in 1.5.0-alpha.32: `bun run test <5 files>`, seconds of tests, waited minutes for a heavy slot. Measured: up to
// 10 named files peak under 1 GB with 2 workers, so they do not queue. Anything that can grow into the suite still does.
test("only a run of a few named test files is small enough to skip the heavy queue", () => {
	const files = (n) => Array.from({ length: n }, (_, i) => `src/lib/a${i}.test.ts`);
	const isFile = (p) => p.endsWith(".ts");
	expect(smallRun(files(1), isFile)).toBe(true);
	expect(smallRun(files(10), isFile)).toBe(true);
	expect(smallRun(files(11), isFile)).toBe(false);
	expect(smallRun([], isFile)).toBe(false);
	// A directory or a name filter matches any number of files; so may a flag's value.
	expect(smallRun(["src/lib"], () => false)).toBe(false);
	expect(smallRun(["crew"], () => false)).toBe(false);
	expect(smallRun([...files(1), "--rerun-each=50"], isFile)).toBe(false);
});
