// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Flow audit, row 19: fields saved only on `change`, so a value typed before Escape closed Settings was not saved.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
await (await import("../../../test/uiKit.ts")).useRealKit("TextField");
const { flushSync, mount, unmount } = await import("svelte");
const { default: TextInput } = await import("./TextInput.svelte");

let app;
afterEach(() => {
	if (app) unmount(app);
	app = undefined;
	document.body.innerHTML = "";
});
function type(el, value) {
	el.value = value;
	el.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
}

test("what was typed is saved when the field goes away, once", () => {
	const saved = [];
	const show = () => {
		app = mount(TextInput, {
			target: document.body,
			props: { label: "args", value: "", onchange: (v) => saved.push(v) },
		});
		flushSync();
		return document.querySelector("input");
	};
	type(show(), "--model opus");
	unmount(app);
	expect(saved).toEqual(["--model opus"]);
	const box = show();
	type(box, "--fast");
	box.dispatchEvent(new Event("change", { bubbles: true }));
	unmount(app);
	app = undefined;
	expect(saved).toEqual(["--model opus", "--fast"]);
});
