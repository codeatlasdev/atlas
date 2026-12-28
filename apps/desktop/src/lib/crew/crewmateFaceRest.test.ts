// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";

// R9 (and #289, docs/perf/linux-webkit-study.md): frames run only for a short moment, until the springs settle, and
// none between two moments, while the window rests or with reduced motion. A busy face is alive; an idle one only
// where the person looks. The clock is faked (its
// 60 s grace is tested in clock.test.ts); the face, its springs and its loop are real.
let resting = false;
const listeners = new Set<(r: boolean) => void>();
await mockModule("#lib/clock.svelte.ts", () => ({
	clock: {
		get resting() {
			return resting;
		},
		onRest: (f) => (listeners.add(f), () => listeners.delete(f)),
		every: () => () => {},
	},
}));
const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/FaceHarness.svelte");

let queue: Map<number, (t: number) => void>;
let n: number;
let now: number;
const real = {
	raf: globalThis.requestAnimationFrame,
	cancel: globalThis.cancelAnimationFrame,
	now: performance.now.bind(performance),
};
let done: (() => void) | undefined;

beforeEach(() => {
	queue = new Map();
	n = 0;
	now = 1000;
	resting = false;
	listeners.clear();
	globalThis.requestAnimationFrame = (cb) => (queue.set(++n, cb), n);
	globalThis.cancelAnimationFrame = (id) => void queue.delete(id);
	performance.now = () => now;
});
afterEach(() => {
	done?.();
	done = undefined;
	globalThis.requestAnimationFrame = real.raf;
	globalThis.cancelAnimationFrame = real.cancel;
	performance.now = real.now;
});

/** Run the pending frames once; returns how many ran. */
function frame(ms = 16) {
	now += ms;
	const cbs = [...queue.values()];
	queue.clear();
	cbs.forEach((cb) => cb(now));
	return cbs.length;
}
function face(state = "idle", lively = false) {
	const target = document.createElement("div");
	document.body.append(target);
	const api = {};
	const app = flushSync(() => mount(Harness, { target, props: { api, state, lively } }));
	done = () => (unmount(app), target.remove());
	api.target = target;
	return api;
}
const setResting = (r: boolean) => ((resting = r), [...listeners].forEach((f) => f(r)));
/** Frames until it asks for no more (bounded). */
const settle = () => {
	let ran = 0;
	while (ran < 500 && frame(16)) ran++;
	return ran;
};

test.each(["idle", "working", "needs_you", "offline"])("no frame is requested at rest: %s", (state) => {
	face(state);
	expect(queue.size).toBe(0);
});

/** Waits (real timers) for the face to do something by itself: a blink, a glance or a frame asked for. */
async function moves(api, ms: number) {
	const before = api.target.innerHTML;
	const end = Date.now() + ms;
	while (Date.now() < end) {
		await new Promise((r) => setTimeout(r, 50));
		flushSync();
		if (queue.size > 0 || api.target.innerHTML !== before) return true;
	}
	return false;
}

test("a working face moves within 3 s by itself, and asks for no frame between two moments", async () => {
	const api = face("working");
	expect(await moves(api, 3000)).toBe(true);
	settle();
	expect(queue.size).toBe(0);
});

test("an idle face the person looks at blinks or glances; one in a list and a sleeping one are still", async () => {
	expect(await moves(face("idle", true), 3000)).toBe(true);
	done!();
	expect(await moves(face("idle"), 2800)).toBe(false);
	done!();
	expect(await moves(face("offline", true), 2800)).toBe(false);
}, 15_000);

test("something that happens moves it for a short moment, and then no frame is requested", () => {
	const api = face();
	api.state("working");
	flushSync();
	const ran = settle();
	expect(ran).toBeGreaterThan(10);
	expect(ran).toBeLessThan(200);
	expect(queue.size).toBe(0);
});

test("in a resting window nothing runs, and a moment under way ends there", () => {
	const api = face();
	api.ack();
	flushSync();
	expect(queue.size).toBe(1);
	setResting(true);
	expect(queue.size).toBe(0);
	api.cheer();
	api.state("failed");
	flushSync();
	expect(queue.size).toBe(0);
	setResting(false);
	expect(queue.size).toBe(0);
});

test("unmounting ends the loop and the clock subscription", () => {
	const api = face();
	api.ack();
	flushSync();
	done();
	done = undefined;
	expect(queue.size).toBe(0);
	expect(listeners.size).toBe(0);
});
