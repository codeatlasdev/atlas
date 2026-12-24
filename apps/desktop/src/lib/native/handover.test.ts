// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { createNativeSurface, reconcileNatives, registerNativeKind } from "./surface.ts";
import { resetHandover } from "./handover.ts";
import { resetHoles } from "./ground.ts";

// Incident (2026-12-23, "the terminal blinks, goes empty and comes back"): a tab or project switch parked the old view at
// once and the page opened its hole on the new one only after it had drawn, so every switch showed an empty pane; a split
// shrank the old view before the new one was there.

const flush = async () => {
	for (let i = 0; i < 20; i++) await Promise.resolve();
};

/** The frame and the bound, driven by hand. */
function clock() {
	let frames: Array<() => void> = [];
	let bounds: Array<() => void> = [];
	return {
		handover: {
			frame: () => new Promise<void>((r) => frames.push(r)),
			after: () => new Promise<void>((r) => bounds.push(r)),
		},
		async frame() {
			await flush();
			for (const f of frames.splice(0)) f();
			await flush();
		},
		async expire() {
			for (const f of bounds.splice(0)) f();
			await flush();
		},
	};
}

const log: string[] = [];
const gates: Record<string, () => void> = {};
const disposers: Array<() => Promise<void>> = [];
let time: ReturnType<typeof clock>;

function pane(id: string, rect = { x: 0, y: 0, w: 800, h: 600 }, over = {}) {
	const slot = document.createElement("div");
	const fill = document.createElement("div");
	fill.setAttribute("data-native-fill", "");
	const state = { visible: false, rect, hold: false };
	slot.getBoundingClientRect = fill.getBoundingClientRect = () =>
		new DOMRect(state.rect.x, state.rect.y, state.rect.w, state.rect.h);
	slot.append(fill);
	document.body.append(slot);
	const surface = createNativeSurface({
		kind: "fake",
		id,
		handover: true,
		slot: () => slot,
		visible: () => state.visible,
		open: async () => void log.push(`open ${id}`),
		place: async (_r, shown) => {
			log.push(`${shown ? "show" : "park"} ${id}`);
			if (shown && state.hold) await new Promise<void>((r) => (gates[id] = r));
			if (shown) log.push(`landed ${id}`);
		},
		release: async () => void log.push(`close ${id}`),
		...over,
	});
	disposers.push(surface.dispose);
	return {
		surface,
		state,
		slot,
		/** Is the page see-through over this slot? */
		open: () => !!fill.style.clipPath,
		set(patch) {
			Object.assign(state, patch);
			void surface.sync();
		},
	};
}

beforeEach(() => {
	document.body.innerHTML = "";
	log.length = 0;
	document.documentElement.classList.add("ground-holes");
	resetHoles();
	time = clock();
	resetHandover(time.handover);
});
afterEach(async () => {
	document.documentElement.classList.remove("ground-holes");
	for (const d of disposers.splice(0)) {
		void d();
		await time.frame();
		await time.expire();
	}
});

async function shown(p) {
	p.set({ visible: true });
	await time.frame();
	await p.surface.settled();
	expect(p.open()).toBe(true);
	log.length = 0;
}

test("a switch keeps the old view until the new one has landed, with the new hole open over it", async () => {
	const a = pane("a");
	await shown(a);
	const b = pane("b");
	b.state.hold = true;
	// the old pane hears first: the order of the page's effects must not matter
	a.set({ visible: false });
	b.set({ visible: true });
	expect(b.open()).toBe(true);
	await time.frame();
	expect(log).toEqual(["open b", "show b"]);
	gates.b();
	await a.surface.settled();
	expect(log).toEqual(["open b", "show b", "landed b", "park a"]);
	expect(b.open()).toBe(true);
});

test("a view that cannot draw does not leave the other program on screen past the bound", async () => {
	const a = pane("a");
	await shown(a);
	const b = pane("b");
	b.state.hold = true;
	a.set({ visible: false });
	b.set({ visible: true });
	await time.frame();
	await time.expire();
	expect(log).toContain("park a");
	expect(b.open()).toBe(false);
	gates.b();
	await b.surface.settled();
	expect(b.open()).toBe(true);
});

test("switched back before the new one landed: the old view is never parked", async () => {
	const a = pane("a");
	await shown(a);
	const b = pane("b");
	b.state.hold = true;
	a.set({ visible: false });
	b.set({ visible: true });
	await time.frame();
	a.set({ visible: true });
	b.set({ visible: false });
	gates.b();
	await time.frame();
	await a.surface.settled();
	await b.surface.settled();
	expect(log).not.toContain("park a");
	expect(log).toContain("park b");
	expect(a.open()).toBe(true);
});

test("with nothing taking its place a hidden view is parked after one frame", async () => {
	const a = pane("a");
	await shown(a);
	a.set({ visible: false });
	expect(a.open()).toBe(false);
	await time.frame();
	expect(log).toEqual(["park a"]);
});

test("a closed pane's view stays until the pane that takes over has landed", async () => {
	const a = pane("a");
	await shown(a);
	const b = pane("b");
	b.state.hold = true;
	const closed = a.surface.dispose();
	b.set({ visible: true });
	expect(b.open()).toBe(true);
	await time.frame();
	expect(log).not.toContain("close a");
	gates.b();
	await closed;
	expect(log.indexOf("close a")).toBeGreaterThan(log.indexOf("landed b"));
});

test("a split shrinks the old view only once the new pane's view is in its place", async () => {
	const a = pane("a");
	await shown(a);
	const b = pane("b", { x: 400, y: 0, w: 400, h: 600 });
	b.state.hold = true;
	b.set({ visible: true });
	a.set({ rect: { x: 0, y: 0, w: 400, h: 600 } });
	expect(b.open()).toBe(true);
	await time.frame();
	expect(log).toEqual(["open b", "show b"]);
	gates.b();
	await a.surface.settled();
	expect(log.indexOf("show a")).toBeGreaterThan(log.indexOf("landed b"));
});

test("a merge parks the other view only once the grown one has landed", async () => {
	const a = pane("a", { x: 0, y: 0, w: 400, h: 600 });
	await shown(a);
	const b = pane("b", { x: 400, y: 0, w: 400, h: 600 });
	await shown(b);
	a.state.hold = true;
	b.set({ visible: false });
	a.set({ rect: { x: 0, y: 0, w: 800, h: 600 } });
	expect(a.open()).toBe(true);
	await time.frame();
	expect(log).not.toContain("park b");
	gates.a();
	await b.surface.settled();
	expect(log.indexOf("park b")).toBeGreaterThan(log.indexOf("landed a"));
});

test("the reconciler parks an owner-less view only after the pane covering it has landed", async () => {
	const orphans: string[] = [];
	const off = registerNativeKind({
		kind: "fake",
		list: async () => ["a", "b"],
		orphan: async (id) => void orphans.push(id),
	});
	const a = pane("a");
	await shown(a);
	// a's pane goes away but its view stays (the tab moved), b arrives over it
	await (async () => {
		const gone = a.surface.dispose();
		await time.frame();
		await gone;
	})();
	const b = pane("b");
	b.state.hold = true;
	b.set({ visible: true });
	await time.frame();
	const done = reconcileNatives();
	await time.frame();
	expect(orphans).toEqual([]);
	gates.b();
	await done;
	expect(orphans).toEqual(["a"]);
	off();
});

test("an arriving view somewhere else opens no hole before it has landed", async () => {
	const a = pane("a", { x: 0, y: 0, w: 400, h: 600 });
	await shown(a);
	const b = pane("b", { x: 500, y: 0, w: 300, h: 600 });
	b.state.hold = true;
	b.set({ visible: true });
	await time.frame();
	expect(b.open()).toBe(false);
	gates.b();
	await b.surface.settled();
	expect(b.open()).toBe(true);
});

// A merge remounts both groups: new surfaces for tabs whose views are on screen, with a divider's width between them.
async function merged() {
	const a = pane("a", { x: 0, y: 0, w: 396, h: 600 });
	await shown(a);
	const b = pane("b", { x: 404, y: 0, w: 396, h: 600 });
	await shown(b);
	const gone = [a.surface.dispose(), b.surface.dispose()];
	const a2 = pane("a");
	const b2 = pane("b");
	a2.state.hold = true;
	a2.set({ visible: true });
	b2.set({ visible: false });
	return { a2, b2, gone };
}

test("a merged pane is see-through at once over the views it takes over, divider and all", async () => {
	const { a2, gone } = await merged();
	expect(a2.open()).toBe(true);
	await time.frame();
	gates.a();
	await a2.surface.settled();
	await Promise.all(gone);
});

test("the view of a tab merged into the background is parked, once the front one has landed", async () => {
	const { a2, b2, gone } = await merged();
	await time.frame();
	expect(log).not.toContain("park b");
	gates.a();
	await a2.surface.settled();
	await b2.surface.settled();
	await Promise.all(gone);
	expect(log.indexOf("park b")).toBeGreaterThan(log.indexOf("landed a"));
});
