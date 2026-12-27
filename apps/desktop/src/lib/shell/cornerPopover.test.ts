// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";

// Regression (#1531): opening the bell froze the app for good, and so did any menu or tooltip. The kit says
// `layerchange` from inside its own effect; the corner's listener read the layer state there, so that effect ran again
// on each change it made itself.
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Popover", "DropdownMenu", "DropdownMenu/DropdownMenuItem", "Tooltip");
const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/CornerPopoverHarness.svelte");

const dispatch = document.dispatchEvent;
let h;
afterEach(() => {
	document.dispatchEvent = dispatch;
	unmount(h);
	document.body.innerHTML = "";
});

test.each(["popover", "menu", "tooltip"])("a %s opened beside the corner is opened once", async (kind) => {
	const target = document.body.appendChild(document.createElement("div"));
	h = flushSync(() => mount(Harness, { target }));
	await new Promise((r) => setTimeout(r, 30));
	// The loop never yields, so no timeout would end it. The hard stop: past 20 changes nobody hears of them, which
	// is what ends it, and the count says it happened.
	// happy-dom passes one event through `dispatchEvent` once per phase: each event counts once.
	const changes = new Set<Event>();
	document.dispatchEvent = (e) => {
		if (e.type === "layerchange") changes.add(e);
		return e.type === "layerchange" && changes.size > 20 ? true : dispatch.call(document, e);
	};
	const trigger = document.querySelector<HTMLButtonElement>(`button.${kind}`);
	// A tooltip opens on keyboard focus, the others on a press.
	if (kind === "tooltip") trigger.focus();
	else trigger.click();
	flushSync();
	await new Promise((r) => setTimeout(r, 50));
	expect(changes.size).toBe(1);
});
