// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { resolve } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { until } from "../../../test/until.ts";

// The theme store needs Vite's `import.meta.glob`, which bun does not have.
await mockModule(
	resolve(import.meta.dir, "../stores/theme.svelte.ts"),
	() => ({ themes: { currentDark: null } }),
	{
		real: false,
	},
);
const { flushSync, mount, unmount } = await import("svelte");
const { default: Hero } = await import("./Hero.svelte");

test("the stage is dark and usable before the globe arrives, which then does", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Hero, { target, props: { onfinish: () => {}, onskip: () => {} } }));
	try {
		const hero = target.querySelector(".hero");
		// The globe paints the night sky: without this a light theme would show the dark theme's text on a light pane.
		expect(hero.style.background).toBe("#03040a");
		expect(target.querySelector("button")).toBeTruthy();
		// Not part of the code a start waits for (bundle-budget.json).
		expect(target.querySelector("canvas")).toBeNull();
		await until(() => target.querySelector("canvas"), "the globe");
	} finally {
		unmount(app);
		target.remove();
	}
});

test("a globe that never arrives leaves the stage, its copy and its buttons, and no error card", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const failed = Promise.withResolvers();
	const app = flushSync(() =>
		mount(Hero, { target, props: { onfinish: () => {}, onskip: () => {}, loadGlobe: () => failed.promise } }),
	);
	try {
		failed.reject(new Error("chunk failed to load"));
		await Bun.sleep(0);
		flushSync();
		expect(target.querySelector("canvas")).toBeNull();
		expect(target.querySelector(".hero").style.background).toBe("#03040a");
		expect(target.querySelector("h1")).toBeTruthy();
		expect(target.querySelector("button")).toBeTruthy();
		expect(target.querySelector('[role="alert"]')).toBeNull();
	} finally {
		unmount(app);
		target.remove();
	}
});
