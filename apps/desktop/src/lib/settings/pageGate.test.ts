// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";

const { flushSync, mount, unmount } = await import("svelte");
const { default: PageGate } = await import("./PageGate.svelte");
const page = await import("../../../test/HeldPage.svelte");

// Found by `bun run ui:check`: rows that arrived late pushed everything below them down.
test("a page stays out of sight until what it loads has answered, and a refusal shows it too", async () => {
	for (const settle of ["resolve", "reject"]) {
		const load = Promise.withResolvers();
		page.next.load = load.promise;
		const target = document.createElement("div");
		const app = flushSync(() => mount(PageGate, { target, props: { page: page.default } }));
		const gate = () => target.querySelector(".gate").style.visibility;
		expect(gate()).toBe("hidden");
		load[settle](new Error("refused"));
		await load.promise.catch(() => {});
		await Promise.resolve();
		flushSync();
		expect(gate()).toBe("");
		unmount(app);
	}
});
