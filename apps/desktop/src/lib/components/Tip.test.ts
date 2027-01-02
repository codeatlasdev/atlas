// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, jest, spyOn, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { resolve } from "node:path";

// `Tip` is the kit's Tooltip plus the command's current key binding drawn as a key. It used to build the
// tooltip lazily on the first pointer/focus event, because a closed kit 0.7.1 tooltip cost an imperative root under
// <body> (codeatlasdev/ui#27) and a space layer carries a dozen. Kit 2.2 renders nothing while closed (kitOverlays.test.ts),
// so the control is the kit's own trigger from the first paint: never re-created, so keyboard focus can never be lost.
// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
await (await import("../../../test/uiKit.ts")).useRealKit("Tooltip", "Kbd");
let binding = "⌘B";
await mockModule(resolve(import.meta.dir, "../keymap.svelte.ts"), () => ({ shortcutFor: () => binding }));

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/TipHarness.svelte");

function setup(props = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(Harness, {
			target,
			props: { label: "Toggle left dock", command: "workspace::ToggleLeftDock", ...props },
		}),
	);
	return { target, done: () => (unmount(app), target.remove()) };
}
const tooltip = () => document.querySelector(".ca-tooltip-content");

test("a Tip renders its control and puts nothing under <body> until it is shown", () => {
	const before = document.body.childNodes.length;
	const { target, done } = setup();
	expect(target.querySelector(".ctl")).not.toBeNull();
	expect(tooltip()).toBeNull();
	expect(document.body.childNodes.length).toBe(before + 1); // only the test's own mount point
	done();
});

test("keyboard focus shows the label with the command's current key binding", async () => {
	const { target, done } = setup();
	target.querySelector(".ctl").focus();
	target.querySelector(".ctl").dispatchEvent(new FocusEvent("focus"));
	flushSync();
	await tick();
	expect(tooltip()?.textContent.replace(/\s+/g, " ").trim()).toBe("Toggle left dock ⌘B");
	expect(tooltip()?.querySelector("kbd")?.textContent).toBe("⌘B");
	done();
});

test("without a command the tooltip is the bare label", async () => {
	const { target, done } = setup({ command: undefined });
	target.querySelector(".ctl").dispatchEvent(new FocusEvent("focus"));
	flushSync();
	await tick();
	expect(tooltip()?.textContent).toBe("Toggle left dock");
	done();
});

test("showing the tooltip never re-creates the control: it keeps keyboard focus and its place", async () => {
	const { target, done } = setup();
	const before = target.querySelector(".ctl");
	before.focus();
	before.dispatchEvent(new FocusEvent("focus"));
	flushSync();
	await tick();
	expect(tooltip()).not.toBeNull();
	expect(target.querySelector(".ctl")).toBe(before);
	expect(document.activeElement).toBe(before);
	done();
});

// The shared clock (`#lib/clock.svelte.ts`) is one per run and listens to these two events: a test that blurs or hides the
// page must say it came back, or every later file that draws on a real frame finds the page resting (#857).
afterEach(() => {
	window.dispatchEvent(new Event("focus"));
	document.dispatchEvent(new Event("visibilitychange"));
});

// Cmd-Tab, a space switch or a hidden window while the pointer rests on the control delivers no pointerleave / blur, so
// a tooltip stayed open over whatever came next. Kit 5.0 closes a hint on window blur and visibilitychange itself
// (FloatingLayer); this keeps it that way.
async function openOnHover(target) {
	const ctl = target.querySelector(".ctl");
	ctl.dispatchEvent(new FocusEvent("focus"));
	flushSync();
	await tick();
	expect(tooltip()).not.toBeNull();
}

test("the tooltip closes when the window loses focus", async () => {
	const { target, done } = setup();
	await openOnHover(target);
	window.dispatchEvent(new Event("blur"));
	flushSync();
	await tick();
	expect(target.querySelector(".ctl").getAttribute("data-state")).toBe("closed");
	done();
});

test("the tooltip closes when the page becomes hidden", async () => {
	const { target, done } = setup();
	await openOnHover(target);
	Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
	document.dispatchEvent(new Event("visibilitychange"));
	Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
	flushSync();
	await tick();
	expect(target.querySelector(".ctl").getAttribute("data-state")).toBe("closed");
	done();
});

test("under the pointer the tooltip waits 400ms", () => {
	// Long after any other tooltip closed: the kit skips the delay while sweeping from one to the next.
	// After the fake timers, which replace the clock too.
	jest.useFakeTimers();
	const later = spyOn(performance, "now").mockReturnValue(3_600_000);
	const { target, done } = setup();
	const over = new MouseEvent("pointermove", { bubbles: true });
	Object.defineProperty(over, "pointerType", { value: "mouse" });
	flushSync(() => target.querySelector(".ctl").dispatchEvent(over));
	flushSync(() => jest.advanceTimersByTime(399));
	expect(tooltip()).toBeNull();
	flushSync(() => jest.advanceTimersByTime(1));
	expect(tooltip()).not.toBeNull();
	done();
	later.mockRestore();
	jest.useRealTimers();
});

// The kit closes a hint when the pointer leaves, on blur and on Escape. A list scrolled by the wheel, or a tab switched
// by a key, moves the control from under a resting pointer and none of those happen: the hint stayed in mid-air.
test("the tooltip closes when what holds its control scrolls", async () => {
	const { target, done } = setup();
	await openOnHover(target);
	target.dispatchEvent(new Event("scroll"));
	flushSync();
	await tick();
	expect(target.querySelector(".ctl").getAttribute("data-state")).toBe("closed");
	done();
});

test("the tooltip closes when a key shortcut moves the view away", async () => {
	const { target, done } = setup();
	await openOnHover(target);
	window.dispatchEvent(new KeyboardEvent("keydown", { key: "2", metaKey: true, bubbles: true }));
	flushSync();
	await tick();
	expect(target.querySelector(".ctl").getAttribute("data-state")).toBe("closed");
	done();
});
