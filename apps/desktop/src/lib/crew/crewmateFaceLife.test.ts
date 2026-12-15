// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { flushSync, mount, unmount } from "svelte";
import Harness from "../../../test/FaceHarness.svelte";

// The face's one-shot moments against the real component and its real spring rig, frame by frame (rAF is driven by the
// test): the nod on a send, the hop with confetti on a well-done, the sheepish and the thinking poses. What the
// face does with the value it mounted with (nothing) is part of it: a remount must never replay a moment.
let queue: Map<number, (t: number) => void>;
let n: number;
let now: number;
let done: (() => void) | undefined;
const real = {
	raf: globalThis.requestAnimationFrame,
	cancel: globalThis.cancelAnimationFrame,
	now: performance.now.bind(performance),
	media: globalThis.matchMedia,
};

beforeEach(() => {
	queue = new Map();
	n = 0;
	now = 1000;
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
	globalThis.matchMedia = real.media;
});

function frame(ms = 16) {
	now += ms;
	const cbs = [...queue.values()];
	queue.clear();
	cbs.forEach((cb) => cb(now));
	flushSync();
}
function frames(count: number, ms = 16) {
	for (let i = 0; i < count; i++) frame(ms);
}
function face(state = "idle") {
	const target = document.createElement("div");
	document.body.append(target);
	const api = {};
	const app = flushSync(() => mount(Harness, { target, props: { api, state } }));
	done = () => (unmount(app), target.remove());
	return { api, target };
}
const bodyY = (t: HTMLElement) =>
	Number(/translate\(0 (-?[\d.e-]+)\)/.exec(t.querySelector(".body").getAttribute("transform"))[1]);
const bodyTilt = (t: HTMLElement) =>
	Number(/rotate\((-?[\d.e-]+) 214 300\)/.exec(t.querySelector(".body").getAttribute("transform"))[1]);
const confetti = (t: HTMLElement) => t.querySelectorAll(".confetti rect").length;

test("a well-done makes the face hop high and throw confetti, once; nothing at mount", () => {
	const { api, target } = face();
	frames(30);
	expect(confetti(target)).toBe(0);
	const rest = bodyY(target);
	api.cheer();
	flushSync();
	let peak = rest;
	let seen = 0;
	for (let i = 0; i < 40; i++) {
		frame();
		peak = Math.min(peak, bodyY(target));
		seen = Math.max(seen, confetti(target));
	}
	expect(peak).toBeLessThan(rest - 40); // a big hop, clear of the breathing sway
	expect(seen).toBeGreaterThanOrEqual(8);
	frames(40); // past the second, in the crewmate's colour or not: the burst is over
	expect(confetti(target)).toBe(0);
});

test("a send makes the face dip toward the composer", () => {
	const { api, target } = face();
	frames(30);
	const rest = bodyY(target);
	api.ack();
	flushSync();
	let low = rest;
	for (let i = 0; i < 12; i++) {
		frame();
		low = Math.max(low, bodyY(target));
	}
	expect(low).toBeGreaterThan(rest + 8);
});

test("a failed face slumps forward and a thinking one leans back; they differ from work and from each other", () => {
	const { api, target } = face();
	frames(30);
	api.state("failed");
	flushSync();
	frames(90);
	expect(bodyTilt(target)).toBeGreaterThan(5);
	expect(bodyY(target)).toBeGreaterThan(4); // slumped: lower than rest
	api.state("thinking");
	flushSync();
	frames(90);
	expect(bodyTilt(target)).toBeLessThan(0);
});

test("with reduced motion a well-done is a brief ring and no movement, and a state takes its pose at once", async () => {
	globalThis.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} });
	const { api, target } = face();
	api.cheer();
	flushSync();
	await Promise.resolve();
	flushSync();
	expect(target.querySelector(".flash")).not.toBeNull();
	expect(queue.size).toBe(0); // no loop, nothing moved
	expect(confetti(target)).toBe(0);
	await new Promise((r) => setTimeout(r, 520));
	flushSync();
	expect(target.querySelector(".flash")).toBeNull();
	api.state("failed");
	flushSync();
	expect(bodyTilt(target)).toBeGreaterThan(5);
});
