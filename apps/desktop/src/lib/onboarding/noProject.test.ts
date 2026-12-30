// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, spyOn, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { resolve } from "node:path";
import { projectsMock } from "../../../test/projectsMock.ts";
import { until } from "../../../test/until.ts";
import { showFirstProject } from "./flow.ts";

// Regression: 1.5.0-alpha.26 first-user pass (01-welcome): a window with no project and no first-run overlay (an agent
// instance, or a welcome dismissed without finishing) showed a blank main pane under the checklist.
test("a no-project window gets the first-project state unless the overlay or the standing hero owns it", () => {
	const open = { done: false };
	const finished = { done: true };
	expect(showFirstProject(open, true, 0, false)).toBe(true);
	expect(showFirstProject(open, true, 0, true)).toBe(false); // the first-run overlay is up
	expect(showFirstProject(finished, true, 0, false)).toBe(false); // the standing Hero draws it
	expect(showFirstProject(open, false, 0, false)).toBe(false); // still loading
	expect(showFirstProject(open, true, 2, false)).toBe(false); // has projects
});

const calls = [];
await mockModule(
	resolve(import.meta.dir, "../components/sidebar/projects.ts"),
	() => projectsMock({ addProject: () => calls.push("add"), showDiscover: () => calls.push("find") }),
	{ real: false },
);
// The standing Hero draws the globe with the theme store, which bun cannot load (Vite-only `import.meta.glob`).
await mockModule(
	resolve(import.meta.dir, "./Hero.svelte"),
	() => ({ default: (at) => at.before("standing hero") }),
	{
		real: false,
	},
);
await (await import("../../../test/uiKit.ts")).useRealKit("EmptyState", "Button", "Alert");
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { onboarding } = await import("./state.svelte.ts");
const { default: NoProject } = await import("../../routes/(app)/NoProject.svelte");

// Its code arrives on demand: an unreadable list must still say why, and never look like an empty one.
test("a list that cannot be read says why and offers to read it again", async () => {
	const refresh = spyOn(store, "refresh").mockImplementation(async () => {});
	store.loaded = true;
	store.projects = [];
	store.listError = "projects.json: expected value at line 3";
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(NoProject, { target }));
	try {
		await until(() => target.textContent.includes("expected value at line 3"), "the reason");
		const buttons = [...target.querySelectorAll("button")];
		expect(buttons.map((b) => b.textContent.trim())).not.toContain("Add project…");
		buttons[0].click();
		expect(refresh).toHaveBeenCalledTimes(1);
	} finally {
		unmount(app);
		target.remove();
		store.listError = null;
		refresh.mockRestore();
	}
});

test("the pane offers Add project… and Find projects on this machine, and says what Atlas does", async () => {
	window.__ATLAS_AGENT__ = true; // no first-run overlay, exactly the instance in the pass
	store.loaded = true;
	store.projects = [];
	onboarding.loaded = true;
	onboarding.state = { ...onboarding.state, done: false };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(NoProject, { target }));
	try {
		await until(() => target.querySelector("button"), "the first-project state");
		const buttons = [...target.querySelectorAll("button")];
		const add = buttons.find((b) => b.textContent.trim() === "Add project…");
		const find = buttons.find((b) => b.textContent.trim() === "Find projects on this machine");
		expect(add && find).toBeTruthy();
		expect(target.textContent).toMatch(/services, terminals and coding agents/);
		add.click();
		find.click();
		expect(calls).toEqual(["add", "find"]);
	} finally {
		unmount(app);
		target.remove();
		delete window.__ATLAS_AGENT__;
	}
});

// The globe's chunk is fetched only here: the pane must still end up with it.
test("a finished welcome with no project draws the standing hero once its code arrives", async () => {
	store.loaded = true;
	store.projects = [];
	onboarding.loaded = true;
	onboarding.state = { ...onboarding.state, done: true };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(NoProject, { target }));
	try {
		await until(() => target.textContent.includes("standing hero"), "the hero");
	} finally {
		unmount(app);
		target.remove();
		onboarding.state = { ...onboarding.state, done: false };
	}
});
