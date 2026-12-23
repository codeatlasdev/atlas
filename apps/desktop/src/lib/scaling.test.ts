// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { cpuMs, expectLinear, expectQuadratic, growthRounds } from "../../test/scaling.ts";

// The editor, redaction and bracket-colour guards rest on these helpers telling a linear pass from a quadratic one on any
// runner. Incidents: a single linear pass measured 38.6 against the bound of 24 (2026-11-19, PR #631's CI), and four
// more CI runs read 25.8 to 31.6 (#1293), against 6.8 to 9.5 locally: the clock counted the CPU of every thread of the
// process, so a JIT, GC or worker thread busy during one sample inflated it. The clock is now the calling thread's, and
// a check passes on the best of its rounds; neither may blur the line the helpers exist to draw: a real quadratic still
// lands far above the bound.

const text = (n: number) => "x".repeat(n);

const linear = (n: number) => {
	const t = text(n);
	return () => {
		let s = 0;
		for (let i = 0; i < t.length; i++) s += t.charCodeAt(i);
		return s;
	};
};

// The classic regression: for each start, scan to the end (what a backtracking regex or a string rebuilt per
// character costs). n / 16 starts keep the small size fast while the growth stays quadratic.
const quadratic = (n: number) => {
	const t = text(n);
	return () => {
		let s = 0;
		for (let start = 0; start < t.length; start += 16)
			for (let i = start; i < t.length; i++) s += t.charCodeAt(i);
		return s;
	};
};

// The big input costs ~64x the small one, and the small sample is sized to `minMs`: at the default 4 ms the big samples
// ran past bun's 5 s test timeout on every run on an AMD laptop (2026-11-23, 10 of 10). 1 ms keeps the ratio (~64
// against a bound of 24) and the whole file in seconds.
const QUADRATIC = { minMs: 1 };

test("a linear pass grows about as much as its input, under the bound", () => {
	expectLinear(linear, 16_384);
});

test("a quadratic pass (a rescan from every position) is over the bound", () => {
	expectQuadratic(quadratic, 2_048, QUADRATIC);
});

test("a quadratic pass fails the linear check, and the message has the ratio of every round", () => {
	let message = "";
	try {
		expectLinear(quadratic, 2_048, QUADRATIC);
	} catch (e) {
		message = e.message;
	}
	expect(message).toMatch(/grew by \d+\.\d, \d+\.\d, \d+\.\d per round/);
	expect(message).toContain("the bound 24");
});

test("a linear pass fails the quadratic check, and the message has the ratio of every round", () => {
	let message = "";
	try {
		expectQuadratic(linear, 16_384);
	} catch (e) {
		message = e.message;
	}
	expect(message).toMatch(/grew by \d+\.\d, \d+\.\d, \d+\.\d per round/);
	expect(message).toContain("quadratic is ~64");
});

test("the clock is the calling thread's: other threads of the process burning CPU do not count", () => {
	// What a loaded CI runner does to a process: JIT, GC or other workers burn CPU on other threads while a sample runs.
	// `process.cpuUsage` (every thread) read that CPU as the sample's own, so a linear pass measured 25.8 to 31.6 against
	// a bound of 24 (#1293). Spinners burn while this thread only sleeps: its own CPU stays near zero (the process
	// total, when the spinners get cores, is several times the sleep).
	const stop = new Int32Array(new SharedArrayBuffer(4));
	const code =
		"onmessage=(e)=>{const f=new Int32Array(e.data);postMessage('up');while(Atomics.load(f,0)===0){}}";
	const url = URL.createObjectURL(new Blob([code], { type: "text/javascript" }));
	const spinners = Array.from({ length: 4 }, () => new Worker(url));
	return Promise.all(
		spinners.map(
			(w) =>
				new Promise((resolve) => {
					w.onmessage = resolve;
					w.postMessage(stop.buffer);
				}),
		),
	)
		.then(() => {
			const t0 = cpuMs();
			Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);
			expect(cpuMs() - t0).toBeLessThan(20);
		})
		.finally(() => {
			Atomics.store(stop, 0, 1);
			for (const w of spinners) w.terminate();
			URL.revokeObjectURL(url);
		});
});

// CI, 2026-12-23: "the cost grew by 999000.0" for a linear pass. That runner's thread clock moves in steps of 1 ms, and
// one reading of the calibration was inflated, so the operation was repeated too few times and its small size read 0.
test("a clock that moves in steps and one inflated reading do not spoil the measure", () => {
	for (const inflated of [1, 2, 3]) {
		let cpu = 0;
		let reads = 0;
		const clock = () => {
			if (++reads === inflated * 2) cpu += 6;
			return Math.floor(cpu);
		};
		const linear = (n: number) => () => void (cpu += n / 100_000);
		for (const ratio of growthRounds(linear, 4800, { clock })) {
			expect(ratio).toBeGreaterThan(5);
			expect(ratio).toBeLessThan(12);
		}
	}
});
