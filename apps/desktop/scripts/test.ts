/**
 * `bun run test`: the desktop suite, sized so it can never freeze the machine it runs on.
 *
 * One worker of this suite peaks around 1.2 GB (6 workers held 7.2 GB, measured 2026-12-16 on the full suite), and
 * `bun test --parallel` alone starts one worker per core: about 14 GB on a 12-core laptop. Two suites at once (two
 * worktrees, two agents) went past its 24 GB and froze it (macOS jetsam: 51 bun processes holding 23.7 GB). So:
 *
 * - on a dev machine with `atlas` the run waits its turn in the machine-wide heavy queue (`atlas run --heavy`), and a run
 *   started inside a heavy job (the gate's `desktop` check) uses that job's slot;
 * - it runs as many workers as its share of the machine allows: its CPU share (`ATLAS_HEAVY_WORKERS`, set by the queue)
 *   and the memory that share holds, whichever is less; without the queue (a CI runner) the cores and 40 % of the memory;
 * - `ATLAS_TEST_WORKERS=N` sets the count by hand.
 *
 * `bun run test` runs `src` in parallel and then `test:one-process` (the two orders that catch leaks between files);
 * `bun run test <files or dirs>` runs only those, in parallel. The test environment (TZ, locale, browser conditions) is
 * always the suite's own.
 */
import { availableParallelism, totalmem } from "node:os";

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

async function run(argv: string[], env?: Record<string, string>): Promise<number> {
	const p = Bun.spawn(argv, { stdio: ["inherit", "inherit", "inherit"], env: { ...process.env, ...env } });
	return await p.exited;
}

if (import.meta.main) {
	const args = process.argv.slice(2);
	const atlas = queueWith(process.env, (b) => Bun.which(b));
	if (atlas) {
		// The marker goes in by hand too: an atlas older than ATLAS_HEAVY_JOB would otherwise queue this run again, for ever.
		const self = ["env", "ATLAS_HEAVY_JOB=1", process.execPath, import.meta.path, ...args];
		process.exit(await run([atlas, "run", "--heavy", "--label", "desktop-test", "--", ...self]));
	}
	const n = workers(process.env, availableParallelism(), Math.floor(totalmem() / 2 ** 20));
	console.error(`desktop tests: ${n} worker(s) (ATLAS_TEST_WORKERS overrides)`);
	const env = { TZ: "UTC", LC_ALL: "en_US.UTF-8" };
	const files = args.length > 0 ? args : ["src"];
	let code = await run(
		["bun", "test", "--conditions", "browser", `--parallel=${n}`, "--timeout", "60000", ...files],
		env,
	);
	if (code === 0 && args.length === 0) code = await run(["bun", "run", "test:one-process"], env);
	process.exit(code);
}
