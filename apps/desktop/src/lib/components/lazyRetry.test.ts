// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, spyOn, test } from "bun:test";
import { until } from "../../../test/until.ts";

await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Dialog");
const { flushSync, mount, unmount } = await import("svelte");
const { docs } = await import("#lib/editor/docs.svelte.ts");
const { m } = await import("#lib/i18n/m.ts");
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

test("starting the page over asks about unsaved edits, which live only in the page", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const reload = spyOn(window.location, "reload").mockImplementation(() => {});
	let dirty = true;
	docs.set("notes", {
		name: "notes.md",
		get dirty() {
			return dirty;
		},
		flush: async () => {},
		keep: async () => true,
		discard: () => (dirty = false),
	});
	const failing = () => Promise.reject(new Error("Importing a module script failed."));
	const app = flushSync(() => mount(Lazy, { target, props: { load: failing, props: {} } }));
	const retry = async () => {
		await until(() => target.querySelector("button"), "a retry button");
		target.querySelector("button").click();
	};
	const answer = async (label) => {
		const button = () =>
			[...document.querySelectorAll("dialog button")].find((b) => b.textContent.trim() === label);
		await until(button, `the answer ${label}`);
		button().click();
		await until(() => !button(), "the question to go");
	};
	try {
		await retry();
		await Bun.sleep(0);
		await retry();
		await until(
			() => reload.mock.calls.length || document.body.textContent.includes("notes.md"),
			"a reload or a question",
		);
		expect(reload).not.toHaveBeenCalled();
		await answer(m.common_action_cancel());
		expect(reload).not.toHaveBeenCalled();
		await retry();
		await answer(m.shell_commands_discard_changes());
		await until(() => reload.mock.calls.length, "the reload");
	} finally {
		docs.delete("notes");
		reload.mockRestore();
		unmount(app);
		target.remove();
	}
});
