// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Complexity checks that hold on a loaded machine. A wall-clock budget ("under 500 ms") measures the machine as much
 * as the code: it failed three times in a row under a load average of 181 with nothing regressed. What a regression
 * changes is how the cost GROWS with the input, so these helpers compare the cost at two sizes in the same process:
 *
 * - the clock is the CPU time of the calling thread (`process.threadCpuUsage`): it does not count the time the
 *   scheduler kept the thread off a core, and not the JIT, GC and worker threads of the same process either, which
 *   `process.cpuUsage` (every thread) did: four CI runs read 25.8 to 31.6 for a linear pass (bound 24, 6.8 to 9.5
 *   locally) because some other thread was busy during the sample of the big size (#1293);
 * - a sample is the minimum of several runs (noise only ever adds time), taken alternately for the two sizes;
 * - the result is a ratio, so the speed of the machine cancels out;
 * - a check passes on the BEST round: noise only adds time, so one clean round shows the cost, and a regression that is
 *   quadratic is ~64 in every round and still red.
 *
 * Growing the input `factor` times costs about `factor` times as much for a linear pass and `factor ** 2` for a
 * quadratic one (a regex that backtracks, a string rebuilt per character, a rescan per item). Where the code under test
 * can count its own work (items visited, calls) a plain counter assertion is better than any clock. The code checked
 * here is builtins (regex, string methods) and pure functions that expose no counter, so it is timed.
 */

/** CPU ms the calling thread has used: not the scheduler's wait, not another thread of the process. */
export const cpuMs = () => {
	const u = process.threadCpuUsage();
	return (u.user + u.system) / 1000;
};

/** ms of `reps` calls of `fn` on `clock`. */
function time(fn: () => unknown, reps: number, clock: () => number): number {
	const t0 = clock();
	for (let k = 0; k < reps; k++) fn();
	return clock() - t0;
}

/**
 * The ratio of CPU time of `prepare(n * factor)()` over `prepare(n)()`, once per round. `prepare` builds the input (not
 * timed) and returns the operation. The operation is repeated enough times that the small size costs at least `minMs`
 * of CPU, several steps of the coarsest clock seen (1 ms). Each round is the minimum of `runs` samples of each size, taken
 * alternately.
 */
export function growthRounds(
	prepare: (n: number) => () => unknown,
	n: number,
	{ factor = 8, runs = 7, minMs = 4, rounds = 3, clock = cpuMs } = {},
): number[] {
	const small = prepare(n);
	const big = prepare(n * factor);
	small();
	big(); // warm up: JIT, caches
	let reps = 1;
	// Every one of three readings, not one: a single inflated reading stopped here with too few repetitions, and on a
	// clock that moves in steps of 1 ms (a CI runner's) the small size then read 0.
	const longEnough = () => [0, 1, 2].every(() => time(small, reps, clock) >= minMs);
	while (!longEnough() && reps < 1 << 22) reps *= 2;
	return Array.from({ length: rounds }, () => {
		let s = Infinity;
		let b = Infinity;
		for (let r = 0; r < runs; r++) {
			s = Math.min(s, time(small, reps, clock));
			b = Math.min(b, time(big, reps, clock));
		}
		return b / Math.max(s, 1e-6);
	});
}

/**
 * The bound for "linear": a linear pass grows `factor` times (cache effects and allocation add some), a quadratic one
 * `factor ** 2`. Three times the linear cost is far from both for the default factor of 8.
 */
export const linearBound = (factor = 8) => factor * 3;

const show = (ratios: number[]) => ratios.map((r) => r.toFixed(1)).join(", ");

/** Throws unless some round measured the cost growing like the input, under `linearBound`. */
export function expectLinear(prepare: (n: number) => () => unknown, n: number, opts = {}) {
	const ratios = growthRounds(prepare, n, opts);
	const bound = linearBound(opts.factor);
	if (Math.min(...ratios) >= bound)
		throw new Error(
			`the cost grew by ${show(ratios)} per round (input x${opts.factor ?? 8}); linear is ~${opts.factor ?? 8}, the bound ${bound}`,
		);
}

/** Throws unless some round measured the cost growing faster than linear, over `linearBound` (the check of the check). */
export function expectQuadratic(prepare: (n: number) => () => unknown, n: number, opts = {}) {
	const ratios = growthRounds(prepare, n, opts);
	const bound = linearBound(opts.factor);
	if (Math.max(...ratios) <= bound)
		throw new Error(
			`the cost grew by ${show(ratios)} per round (input x${opts.factor ?? 8}); quadratic is ~${(opts.factor ?? 8) ** 2}, the bound ${bound}`,
		);
}
