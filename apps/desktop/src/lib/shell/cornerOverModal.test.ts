// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";

// Regression #1525: a toast raised from a dialog was painted under it and inert (`showModal()` covers everything outside
// the dialog, whatever its z-index), so its Undo could not be pressed. Real column, real card, real kit dialogs.
await (await import("../../../test/uiKit.ts")).useRealKit("Dialog", "Button");
const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/CornerDialogHarness.svelte");
const { corner } = await import("./corner.svelte.ts");

// Reduced motion: cards come and go at once, so nothing is left animating when the test ends.
const realMatchMedia = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	addEventListener() {},
	removeEventListener() {},
	media: q,
});
let presses = 0;
const target = document.body.appendChild(document.createElement("div"));
const h = flushSync(() => mount(Harness, { target, props: { onpress: () => presses++ } }));
afterAll(() => {
	unmount(h);
	target.remove();
	corner.reset();
	window.matchMedia = realMatchMedia;
});

const settle = async () => {
	flushSync();
	await new Promise((r) => setTimeout(r, 30));
	flushSync();
};
const column = () => document.getElementById("atlas-corner")!;
const inDialog = (body: string) => {
	const d = column().parentElement!;
	return d.tagName === "DIALOG" && d.textContent!.includes(body) && column().matches(":popover-open");
};
async function press() {
	const undo = column().querySelector<HTMLElement>(".undo")!;
	undo.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
	undo.click();
	await settle();
}

test("the corner follows the topmost dialog, a press on a card closes nothing, and it goes home after", async () => {
	await settle();
	const home = column().parentElement;

	h.open(true);
	await settle();
	expect(inDialog("outer body")).toBe(true);
	await press();
	expect(presses).toBe(1);
	expect(h.isOpen()).toEqual([true, false]);

	h.open(true, true);
	await settle();
	expect(inDialog("inner body")).toBe(true);
	await press();
	expect(h.isOpen()).toEqual([true, true]);

	h.open(true, false);
	await settle();
	expect(inDialog("outer body")).toBe(true);

	h.open(false);
	await settle();
	expect(column().parentElement).toBe(home);
	// The closing dialog stays painted in the top layer while it fades: the column has to be up there too.
	expect([column().popover, column().matches(":popover-open")]).toEqual(["manual", true]);
	await press();
	expect(presses).toBe(3);

	h.open(true);
	await settle();
	h.drop();
	await settle();
	expect(column().parentElement).toBe(home);
	expect(column().isConnected).toBe(true);
});
