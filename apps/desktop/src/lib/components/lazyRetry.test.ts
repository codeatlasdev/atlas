// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { until } from "../../../test/until.ts";

const { flushSync, mount, unmount } = await import("svelte");
const { default: Lazy } = await import("./Lazy.svelte");
const { default: Stand } = await import("../../../test/StandIn.svelte");

test("a view whose code did not load can be asked for again", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	let asked = 0;
	const load = () =>
		++asked === 1
			? Promise.reject(new Error("Importing a module script failed."))
			: Promise.resolve({ default: Stand });
	const app = flushSync(() => mount(Lazy, { target, props: { load, props: {} } }));
	try {
		await until(() => target.querySelector("button"), "a retry button");
		target.querySelector("button").click();
		await until(() => !target.textContent.includes("Importing a module script failed"), "the view");
		expect(asked).toBe(2);
	} finally {
		unmount(app);
		target.remove();
	}
});
