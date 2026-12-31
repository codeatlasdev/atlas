/**
 * `bun run test`: the desktop suite, sized so it can never freeze the machine it runs on.
 *
 * One worker of this suite peaks around 1.2 GB (6 workers held 7.2 GB, measured 2026-12-16 on the full suite), and
 * `bun test --parallel` alone starts one worker per core: about 14 GB on a 12-core laptop. Two suites at once (two
 * worktrees, two agents) went past its 24 GB and froze it (macOS jetsam: 51 bun processes holding 23.7 GB). So:
 *
 * - on a dev machine with `atlas` the run waits its turn in the machine-wide heavy queue (`atlas run --heavy`, which says
 *   what it waits behind and for how long; `atlas machine queue status --json`), and a run started inside a heavy job (the gate's
 *   `desktop` check) uses that job's slot; a run naming at most 10 test files does not queue and runs them in one process;
 * - it runs as many workers as its share of the machine allows: its CPU share (`ATLAS_HEAVY_WORKERS`, set by the queue)
 *   and the memory that share holds, whichever is less; without the queue (a CI runner) the cores and 40 % of the memory;
 * - `ATLAS_TEST_WORKERS=N` sets the count by hand.
 *
 * `bun run test` is the whole suite as CI runs it (scripts/test-one-process.ts): sorted and reversed, at the same time
 * when the share has two workers, then the leak cases; `ATLAS_TEST_SUITE=elsewhere` leaves it out (CI's `desktop:check`,
 * whose suite is in jobs of its own). `bun run test <files or dirs>` runs only those (more than 10 in parallel). The test environment
 * (TZ, locale, browser conditions) is always the suite's own.
 */
import { existsSync, statSync } from "node:fs";
import { availableParallelism, totalmem } from "node:os";
import { join } from "node:path";
import { ONE_PROCESS_MODES, preflightProblem, queueWith, smallRun, workers } from "./testWorkers.ts";

async function run(argv: string[], env?: Record<string, string>): Promise<number> {
	const p = Bun.spawn(argv, { stdio: ["inherit", "inherit", "inherit"], env: { ...process.env, ...env } });
	return await p.exited;
}

/** The two orders side by side (the second one's output held back, so they do not interleave), then the cases. */
async function suite(together: boolean): Promise<number> {
	const script = join(import.meta.dir, "test-one-process.ts");
	const [sorted, reversed, cases] = ONE_PROCESS_MODES.map((m) => [process.execPath, script, ...(m ? [m] : [])]);
	let code = 0;
	if (together) {
		const second = Bun.spawn(reversed!, { stdio: ["ignore", "pipe", "pipe"] });
		const held = Promise.all([new Response(second.stdout).text(), new Response(second.stderr).text()]);
		code = await run(sorted!);
		const [out, err] = await held;
		// Written to the end before the exit, which cuts what a pipe has not taken yet: the failures are the last lines.
		await Bun.write(Bun.stdout, out);
		await Bun.write(Bun.stderr, err);
		code ||= await second.exited;
	} else code = (await run(sorted!)) || (await run(reversed!));
	return code || (await run(cases!));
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
	// A few files run in one process: `--parallel` isolates each file, several times the CPU for so few.
	const one = small && !process.env.ATLAS_TEST_WORKERS;
	const n = one ? 1 : share;
	const why = atlas && small ? `, ${args.length} named file(s): not queued` : "";
	if (args.length > 0)
		console.error(`desktop tests: ${one ? "one process" : `${n} worker(s)`}${why} (ATLAS_TEST_WORKERS overrides)`);
	if (args.length === 0) {
		if (process.env.ATLAS_TEST_SUITE === "elsewhere") process.exit(0);
		console.error(`desktop tests: the whole suite, sorted and reversed${n > 1 ? " at once" : ""}`);
		process.exit(await suite(n > 1));
	}
	const env = { TZ: "UTC", LC_ALL: "en_US.UTF-8" };
	const code = await run(
		["bun", "test", "--conditions", "browser", ...(one ? [] : [`--parallel=${n}`]), "--timeout", "60000", ...args],
		env,
	);
	process.exit(code);
}
