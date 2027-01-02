// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// Regression (#849 sweep): the guided tour on a screen that lacks some or all of its anchors (no project, no service
// cards, a panel that goes away mid-tour). Real Tour, real onboarding state; the anchors are plain elements with a box
// (happy-dom lays nothing out, so the boxes are given).
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("Kbd", "Button", "Dialog");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Tour } = await import("../../../test/TourHostHarness.svelte");
const { onboarding } = await import("./state.svelte.ts");
const { readFacts } = await import("#lib/errors/facts.ts");

class FakeResizeObserver {
	observe() {}
	unobserve() {}
	disconnect() {}
}
let target;
let tour;
let anchors;
const realRO = globalThis.ResizeObserver;
beforeEach(() => {
	globalThis.ResizeObserver = FakeResizeObserver;
	onboarding.state = { done: false, toured: false, checklist: { done: [], dismissed: false } };
	onboarding.tourOpen = true;
	anchors = document.createElement("div");
	document.body.append(anchors);
	target = document.createElement("div");
	document.body.append(target);
});
afterEach(() => {
	if (tour) unmount(tour);
	tour = undefined;
	target.remove();
	anchors.remove();
	onboarding.tourOpen = false;
	globalThis.ResizeObserver = realRO;
});

function anchor(name) {
	const el = document.createElement("div");
	el.dataset.tour = name;
	el.getBoundingClientRect = () => ({ x: 10, y: 10, width: 100, height: 30, top: 10, left: 10 });
	anchors.append(el);
	return el;
}
const open = async () => {
	tour = flushSync(() => mount(Tour, { target }));
	await tick();
	flushSync();
};
const card = () => document.querySelector('[data-testid="tour"]');
const stepText = () => document.querySelector('[data-testid="tour-step"]')?.textContent.trim();
const click = async (id) => (
	document.querySelector(`[data-testid="${id}"]`).click(),
	await tick(),
	flushSync()
);
const key = (k) => {
	const e = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true });
	window.dispatchEvent(e);
	return e;
};

test("with only some anchors on screen the tour walks exactly those, in order, and Next on the last one finishes it", async () => {
	anchor("sidebar");
	anchor("palette");
	await open();
	expect(stepText()).toBe("1 of 2");
	await click("tour-next");
	expect(stepText()).toBe("2 of 2");
	await click("tour-back");
	expect(stepText()).toBe("1 of 2");
	await click("tour-next");
	await click("tour-next");
	expect(onboarding.tourOpen).toBe(false);
	expect(onboarding.state.toured).toBe(true);
});

for (const how of ["Skip button", "Escape", "click outside"]) {
	test(`${how} on a screen with a single anchor closes the tour`, async () => {
		anchor("sidebar");
		await open();
		expect(card()).not.toBeNull();
		if (how === "Skip button") await click("tour-skip");
		else if (how === "Escape") key("Escape");
		else document.querySelector(".scrim").click();
		await tick();
		expect(onboarding.tourOpen).toBe(false);
		expect(onboarding.state.toured).toBe(true);
	});
}

test("a screen with no anchor at all shows no tour and closes it", async () => {
	await open();
	expect(card()).toBeNull();
	expect(onboarding.tourOpen).toBe(false);
});

test("the open tour reports its step for an error report, and stops reporting when it closes", async () => {
	anchor("sidebar");
	anchor("palette");
	await open();
	expect(readFacts().Tour).toBe("step 1 of 2 (sidebar)");
	await click("tour-next");
	expect(readFacts().Tour).toBe("step 2 of 2 (palette)");
	await click("tour-skip");
	expect(readFacts().Tour).toBeUndefined();
});

test("when every anchor goes away mid-tour the tour ends instead of staying invisible and swallowing Enter and the arrows", async () => {
	const sidebar = anchor("sidebar");
	await open();
	expect(card()).not.toBeNull();
	// The screen changed under the tour (project removed, view switched): its only anchor is gone, then a layout event.
	sidebar.remove();
	document.dispatchEvent(new Event("transitionend"));
	await until(() => !card(), "the tour card is gone");
	expect(onboarding.tourOpen).toBe(false);
	for (const k of ["Enter", "ArrowRight", "ArrowLeft"]) expect(key(k).defaultPrevented).toBe(false);
});

test("a tour left with Skip starts again at the step it was left on", async () => {
	anchor("sidebar");
	anchor("palette");
	await open();
	await click("tour-next");
	await click("tour-skip");
	onboarding.tourOpen = true;
	flushSync();
	await tick();
	flushSync();
	expect(stepText()).toBe("2 of 2");
});
