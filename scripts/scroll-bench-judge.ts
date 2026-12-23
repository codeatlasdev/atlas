/**
 * The maths of `scripts/scroll-bench.ts`: what one injected scroll gesture cost and how smooth it was, and the budget
 * it is held to. Pure; times are ms, positions are rows from the start of history.
 */

export interface Recording {
	/** When each injected event was delivered, in trace order. */
	injected: number[];
	/** Wheel events that reached the terminal. */
	wheel: number[];
	/** Presented frames: [time, top line of the viewport, fractional]. */
	frames: [number, number][];
}

export interface Metrics {
	/** Events that carried a delta. */
	events: number;
	/** Wheel calls the terminal received. */
	delivered: number;
	/** Injection → the first presented frame whose viewport moved. NaN when the viewport never moves. */
	latencyP50: number;
	latencyP95: number;
	/** Between two consecutive moving frames while events keep arriving. */
	intervalP50: number;
	intervalP95: number;
	/** Refreshes with input pending and no new position. */
	dropped: number;
	/** Rows the viewport moved between two presented frames. */
	stepP50: number;
	stepMax: number;
	/** Rows the viewport travelled in all. */
	travel: number;
}

export function pct(values: number[], p: number): number {
	if (!values.length) return Number.NaN;
	const s = [...values].sort((a, b) => a - b);
	return s[Math.floor(((s.length - 1) * p) / 100)]!;
}

/** `moves[i]` says whether trace event `i` carried a delta. */
export function measure(r: Recording, moves: boolean[], hz: number): Metrics {
	const refresh = 1000 / hz;
	const at = r.injected.filter((_, i) => moves[i]);
	// The frames in which the viewport is somewhere else than in the frame before.
	const moved: { t: number; step: number }[] = [];
	for (let i = 1; i < r.frames.length; i++) {
		const step = Math.abs(r.frames[i]![1] - r.frames[i - 1]![1]);
		if (step > 1e-3) moved.push({ t: r.frames[i]![0], step });
	}
	const latency: number[] = [];
	for (const t of at) {
		const f = moved.find((m) => m.t >= t);
		if (f) latency.push(f.t - t);
	}
	// Intervals only inside a stretch of input: a gap in the events (a notch wheel) is not a dropped frame.
	const intervals: number[] = [];
	let dropped = 0;
	for (let i = 1; i < moved.length; i++) {
		const [a, b] = [moved[i - 1]!.t, moved[i]!.t];
		const pending = at.filter((t) => t > a && t < b - refresh);
		const first = at.find((t) => t > a);
		if (first === undefined || first - a > 2 * refresh) continue;
		intervals.push(b - a);
		if (pending.length) dropped += Math.max(0, Math.round((b - a) / refresh) - 1);
	}
	return {
		events: at.length,
		delivered: r.wheel.length,
		latencyP50: pct(latency, 50),
		latencyP95: pct(latency, 95),
		intervalP50: pct(intervals, 50),
		intervalP95: pct(intervals, 95),
		dropped,
		stepP50: pct(
			moved.map((m) => m.step),
			50,
		),
		stepMax: moved.length ? Math.max(...moved.map((m) => m.step)) : 0,
		travel: moved.reduce((a, m) => a + m.step, 0),
	};
}

/**
 * The budget, at the display's refresh. Latency: the frame after the one in flight (2 refreshes) plus the IPC hop.
 * A frame interval of one refresh plus scheduler slack; a handful of late frames in a whole gesture.
 */
export const budget = (hz: number) => ({
	latencyP95: 2 * (1000 / hz) + 8,
	intervalP95: 1.35 * (1000 / hz),
	droppedShare: 0.05,
});

/** What is wrong with a scrollback scene (empty = within budget). */
export function check(name: string, m: Metrics, hz: number): string[] {
	const b = budget(hz);
	const bad: string[] = [];
	const over = (what: string, v: number, max: number) => {
		if (!(v <= max)) bad.push(`${name}: ${what} ${v.toFixed(1)} over ${max.toFixed(1)}`);
	};
	over("latency p95 ms", m.latencyP95, b.latencyP95);
	// A notch wheel has no stream to pace.
	if (!name.startsWith("wheel")) {
		over("frame interval p95 ms", m.intervalP95, b.intervalP95);
		over("dropped frames", m.dropped, Math.ceil(b.droppedShare * m.events));
	}
	if (!(m.travel > 0)) bad.push(`${name}: the viewport never moved`);
	return bad;
}
