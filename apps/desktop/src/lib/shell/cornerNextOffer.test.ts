// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";

// Regression #1525: after "Not now" the card moved on to the next agent's offer but kept the first one's claim: nothing
// was drawn, and that claim held back every later suggestion, the update card too.
const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/CornerOfferHarness.svelte");
const { corner } = await import("./corner.svelte.ts");

const realMatchMedia = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	addEventListener() {},
	removeEventListener() {},
	media: q,
});
let app;
afterAll(() => {
	if (app) unmount(app);
	corner.reset();
	window.matchMedia = realMatchMedia;
	document.body.innerHTML = "";
});
const settle = async () => (flushSync(), await new Promise((r) => setTimeout(r, 30)), flushSync());
const drawn = () => [...document.querySelectorAll("[data-corner-card]")].map((c) => c.dataset.cornerCard);

test("the next offer takes the place of the one answered, and what waits still gets its turn", async () => {
	app = flushSync(() => mount(Harness, { target: document.body }));
	await settle();
	expect(drawn()).toEqual(["integration:omp"]);
	app.next();
	await settle();
	expect(drawn()).toEqual(["integration:claude"]);
	app.updated();
	app.next();
	await settle();
	expect(drawn()).toEqual(["updated"]);
});
