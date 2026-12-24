/**
 * `bun run test`: the desktop suite, sized so it can never freeze the machine it runs on.
 *
 * One worker of this suite peaks around 1.2 GB (6 workers held 7.2 GB, measured 2026-12-16 on the full suite), and
 * `bun test --parallel` alone starts one worker per core: about 14 GB on a 12-core laptop. Two suites at once (two
 * worktrees, two agents) went past its 24 GB and froze it (macOS jetsam: 51 bun processes holding 23.7 GB). So:
 *
 * - on a dev machine with `atlas` the run waits its turn in the machine-wide heavy queue (`atlas run --heavy`, which says
 *   what it waits behind and for how long; `atlas heavy status --json`), and a run started inside a heavy job (the gate's
 *   `desktop` check) uses that job's slot; a run naming at most 10 test files does not queue and uses 2 workers;
 * - it runs as many workers as its share of the machine allows: its CPU share (`ATLAS_HEAVY_WORKERS`, set by the queue)
 *   and the memory that share holds, whichever is less; without the queue (a CI runner) the cores and 40 % of the memory;
 * - `ATLAS_TEST_WORKERS=N` sets the count by hand.
 *
 * `bun run test` runs `src` and `gallery` in parallel and then `test:one-process` (the two orders that catch leaks between files);
 * `ATLAS_TEST_ONE_PROCESS=0` leaves that second part out (CI runs its three modes as jobs of their own, in parallel);
 * `bun run test <files or dirs>` runs only those, in parallel. The test environment (TZ, locale, browser conditions) is
 * always the suite's own.
 */
import { existsSync, statSync } from "node:fs";
import { availableParallelism, totalmem } from "node:os";
import { join } from "node:path";
import { preflightProblem, queueWith, SMALL_WORKERS, smallRun, workers } from "./testWorkers.ts";

async function run(argv: string[], env?: Record<string, string>): Promise<number> {
	const p = Bun.spawn(argv, { stdio: ["inherit", "inherit", "inherit"], env: { ...process.env, ...env } });
	return await p.exited;
}

if (import.meta.main) {
	const args = process.argv.slice(2);
	// Before the queue: a missing install or icons would otherwise surface only after the wait for a slot.
	const problem = preflightProblem((rel) => existsSync(join(import.meta.dir, "..", rel)));
	if (problem) {
		console.error(problem);
		process.exit(1);
	}
	const small = smallRun(args, (p) => existsSync(p) && statSync(p).isFile());
	const atlas = queueWith(process.env, (b) => Bun.which(b));
	if (atlas && !small) {
		// The marker goes in by hand too: an atlas older than ATLAS_HEAVY_JOB would otherwise queue this run again, for ever.
		const self = ["env", "ATLAS_HEAVY_JOB=1", process.execPath, import.meta.path, ...args];
		process.exit(await run([atlas, "run", "--heavy", "--label", "desktop-test", "--", ...self]));
	}
	const share = workers(process.env, availableParallelism(), Math.floor(totalmem() / 2 ** 20));
	const n = small && !process.env.ATLAS_TEST_WORKERS ? Math.min(SMALL_WORKERS, share) : share;
	const why = atlas && small ? `, ${args.length} named file(s): not queued` : "";
	console.error(`desktop tests: ${n} worker(s)${why} (ATLAS_TEST_WORKERS overrides)`);
	const env = { TZ: "UTC", LC_ALL: "en_US.UTF-8" };
	const files = args.length > 0 ? args : ["src", "gallery"];
	let code = await run(
		["bun", "test", "--conditions", "browser", `--parallel=${n}`, "--timeout", "60000", ...files],
		env,
	);
	if (code === 0 && args.length === 0 && process.env.ATLAS_TEST_ONE_PROCESS !== "0")
		code = await run(["bun", "run", "test:one-process"], env);
	process.exit(code);
}
