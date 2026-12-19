// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";

// A select for a setting that is saved when chosen and can be refused (#1321): it shows the choice, and goes back to the
// saved value, with no error of its own, when the save says no.
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.useRealKit("Select");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: SavedSelect } = await import("./SavedSelect.svelte");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});
const settle = async () => {
	for (let i = 0; i < 6; i++) await tick();
	flushSync();
};
const options = [
	{ value: "ask", label: "Ask" },
	{ value: "full", label: "Full bypass" },
];
async function render(save, value = "ask") {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SavedSelect, { target, props: { value, options, label: "Mode", save } }));
	done = () => unmount(app);
	await settle();
	return target;
}
const shown = (t) => t.querySelector(".ca-sel button").textContent.trim();
const pick = async (t, text) => {
	t.querySelector(".ca-sel button").click();
	await settle();
	[...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === text).click();
	await settle();
};

test("a refused save puts the field back on the saved value, without an error", async () => {
	const asked: string[] = [];
	const t = await render(async (v) => (asked.push(v), false));
	await pick(t, "Full bypass");
	expect(asked).toEqual(["full"]);
	expect(shown(t)).toContain("Ask");
	expect(t.querySelector('[role="alert"]')).toBeNull();
});

test("an accepted save keeps the choice", async () => {
	const t = await render(async () => true);
	await pick(t, "Full bypass");
	expect(shown(t)).toContain("Full bypass");
});
