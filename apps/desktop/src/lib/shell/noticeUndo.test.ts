// @ts-nocheck bun test runtime types are not part of the app tsconfig
// "Removed Revisor" with an Undo used to vanish on press, saying nothing (#1525). The card now answers once the thing is
// back, says nothing false when putting it back failed, and draws the time it has left.
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";
import { until } from "../../../test/until.ts";

// The real kit, queue included: these tests press a real toast's button. No stub of it may be installed here.
const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount } = await import("svelte");
const { default: CornerStack } = await import("./CornerStack.svelte");
const { marked, undoAction } = await import("./notice.svelte.ts");

// Reduced motion: cards come and go at once, so none is mid-flight when the column is unmounted.
const realMatchMedia = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	addEventListener() {},
	removeEventListener() {},
	media: q,
});
afterAll(() => (window.matchMedia = realMatchMedia));

let app;
function show(run) {
	app = flushSync(() => mount(CornerStack, { target: document.body }));
	marked("removed").info("Removed Revisor", { action: undoAction("Undo", "Revisor is back", run) });
	flushSync();
}
afterEach(() => {
	for (const t of [...toast.items]) toast.remove(t.id);
	flushSync();
	unmount(app);
	document.body.innerHTML = "";
});

const card = () => document.querySelector("[data-corner-card]");
const undo = () => [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "Undo");

test("Undo answers on the same card once it has worked, and the line of time goes with the action", async () => {
	let back = 0;
	show(async () => void back++);
	expect(card().querySelector(".life")).not.toBeNull();
	undo().click();
	await until(() => card()?.textContent.includes("Revisor is back"), "the answer");
	expect(back).toBe(1);
	expect(document.querySelectorAll("[data-corner-card]").length).toBe(1);
	expect(undo()).toBeUndefined();
	expect(card().querySelector(".life")).toBeNull();
	// The answer has its own short time: the press had stopped the toast's clock, and nothing else starts it again.
	await until(() => !toast.items.length, "the answer to leave");
}, 45_000);

test("an Undo that failed says why and never claims the thing is back", async () => {
	show(async () => {
		throw new Error("the server is gone");
	});
	undo().click();
	await until(() => document.body.textContent.includes("the server is gone"), "the error");
	expect(document.body.textContent).not.toContain("Revisor is back");
});

test("an Undo that reported its own failure leaves without an answer", async () => {
	show(async () => false);
	undo().click();
	await until(() => !toast.items.length, "the card gone");
	expect(document.body.textContent).not.toContain("Revisor is back");
});
