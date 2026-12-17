/**
 * How many workers `bun run test` runs and whether it queues itself (scripts/test.ts). No Bun globals: the app's
 * type check reads this through its test (src/lib/testWorkers.test.ts).
 */
/** Peak memory of one worker (MB): the 1.2 GB measured, with room for the suite to grow. */
export const WORKER_MB = 1300;
/** Share of the memory a run without the queue may take: two such runs at once still leave the machine room. */
const UNQUEUED_MEM_SHARE = 0.4;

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
