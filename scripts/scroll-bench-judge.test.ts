import { describe, expect, test } from "bun:test";
import { check, measure, type Recording } from "./scroll-bench-judge.ts";

/** Events every 8 ms, one frame per `every` ms that moves one row, drawn `lag` ms after the first event. */
function gesture(n: number, every: number, lag: number): { r: Recording; moves: boolean[] } {
	const injected = Array.from({ length: n }, (_, i) => i * 8);
	const frames: [number, number][] = [[-100, 0]];
	for (let t = lag, row = 1; t <= injected.at(-1)! + lag; t += every, row++) frames.push([t, row]);
	return { r: { injected, wheel: injected, frames }, moves: injected.map(() => true) };
}

describe("scroll bench judge", () => {
	test("a frame every refresh passes", () => {
		const { r, moves } = gesture(60, 16.7, 10);
		const m = measure(r, moves, 60);
		expect(m.dropped).toBe(0);
		expect(m.intervalP95).toBeCloseTo(16.7);
		expect(check("trackpad", m, 60)).toEqual([]);
	});

	test("a frame every third refresh while events arrive is dropped frames and a long interval", () => {
		const { r, moves } = gesture(60, 50, 10);
		const m = measure(r, moves, 60);
		expect(m.dropped).toBeGreaterThan(10);
		expect(check("trackpad", m, 60).join()).toContain("interval");
	});

	test("the pause between two notches of a wheel is not a dropped frame", () => {
		const injected = [0, 100, 200];
		const m = measure(
			{ injected, wheel: injected, frames: [[-10, 0], [5, 3], [105, 6], [205, 9]] },
			[true, true, true],
			60,
		);
		expect(m.dropped).toBe(0);
		expect(m.latencyP95).toBeCloseTo(5);
		expect(m.travel).toBe(9);
	});

	test("a viewport that never moves fails", () => {
		const m = measure({ injected: [0], wheel: [], frames: [[1, 4], [20, 4]] }, [true], 60);
		expect(check("wheel-slow", m, 60).join()).toContain("never moved");
	});
});
