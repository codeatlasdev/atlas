/**
 * How many workers `bun run test` runs and whether it queues itself (scripts/test.ts). No Bun globals: the app's
 * type check reads this through its test (src/lib/testWorkers.test.ts).
 */
/** Peak memory of one worker (MB): the 1.2 GB measured, with room for the suite to grow. */
export const WORKER_MB = 1300;
/** Share of the memory a run without the queue may take: two such runs at once still leave the machine room. */
const UNQUEUED_MEM_SHARE = 0.4;

/** Named test files a run may have and still skip the heavy queue, and the workers it then gets: measured
 * 2026-12-22, up to 10 files peak under 1 GB and 3 cores (the queue is for the 12-worker suite, ~14 GB). */
export const SMALL_FILES = 10;
export const SMALL_WORKERS = 2;

/** Whether `args` name only a few test files (no directory, filter or flag, which can stand for any number). */
export function smallRun(args: string[], isFile: (path: string) => boolean): boolean {
	return args.length > 0 && args.length <= SMALL_FILES && args.every((a) => /\.test(\.svelte)?\.ts$/.test(a) && isFile(a));
}

/** The flags of `scripts/test-one-process.ts`, one per run of the whole suite: the two orders, then the leak cases.
 * CI has one matrix job for each (ci.yml `frontend-one-process`). */
export const ONE_PROCESS_MODES = ["", "--reverse", "--cases"] as const;

/** How many `bun test` workers to run. Pure, for tests. */
export function workers(env: Record<string, string | undefined>, cores: number, memMb: number): number {
	const forced = Number(env.ATLAS_TEST_WORKERS);
	if (Number.isInteger(forced) && forced > 0) return forced;
	// An atlas older than ATLAS_HEAVY_WORKERS gives the same share as CARGO_BUILD_JOBS.
	const share = Number(env.ATLAS_HEAVY_WORKERS ?? (env.ATLAS_HEAVY_JOB ? env.CARGO_BUILD_JOBS : undefined));
	const queued = Number.isInteger(share) && share > 0;
	// In the queue, the job's share of the cores holds the same share of the memory.
	const cpu = queued ? Math.min(share, cores) : cores;
	const budgetMb = queued ? (memMb * cpu) / cores : memMb * UNQUEUED_MEM_SHARE;
	return Math.max(1, Math.min(cpu, Math.floor(budgetMb / WORKER_MB)));
}

/**
 * Whether to queue this run: a machine with `atlas`, not already inside a heavy job, not a GitHub Actions runner (one
 * job per runner). Not `CI`: coding agents set `CI=true` in their shells, and they are the ones that pile suites up.
 */
export function queueWith(
	env: Record<string, string | undefined>,
	which: (bin: string) => string | null,
): string | null {
	if (env.GITHUB_ACTIONS === "true" || env.ATLAS_HEAVY_JOB) return null;
	return which("atlas");
}

/**
 * What a checkout lacks before its tests can run, with the command to run (null: nothing). `exists` takes a path
 * relative to apps/desktop. Read by test/preflight.ts (the first preload) and by scripts/test.ts before it queues: a
 * run that waits 25 minutes in the heavy queue must not then die on a missing `bun install`.
 */
export function preflightProblem(exists: (rel: string) => boolean): string | null {
	if (!exists("node_modules/@inlang/paraglide-js/package.json"))
		return "apps/desktop has no usable node_modules: run `bun install --frozen-lockfile --cwd apps/desktop` (or `bun run desktop:test` from the repo root, which does it) and run the tests again.";
	if (!exists("src/lib/icon-data/icons.json"))
		return "apps/desktop has no src/lib/icon-data/icons.json (generated, not committed): run `bun run --cwd apps/desktop icons` (or `bun run desktop:test` from the repo root, which does it) and run the tests again.";
	return null;
}
