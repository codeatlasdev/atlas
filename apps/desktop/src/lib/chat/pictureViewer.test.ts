// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { until } from "../../../test/until.ts";

// "Imagem copiada" floated in the corner of the full-screen viewer, above the thumbnails, far from the button pressed.
await (await import("../../../test/uiKit.ts")).installUiKit();
const { toast } = await import("@codeatlasdev/ui");
const { mount, unmount, flushSync } = await import("svelte");
const { default: Harness } = await import("../../../gallery/PictureViewerScene.svelte");

const corner = [];
toast.success = toast.info = (text) => corner.push(text);
globalThis.ClipboardItem = class {
	constructor(items) {
		this.items = items;
	}
};
Object.defineProperty(navigator, "clipboard", { configurable: true, value: { write: async () => {} } });

let app;
afterEach(() => {
	if (app) unmount(app);
	app = undefined;
	corner.length = 0;
	document.body.innerHTML = "";
});

test("copying a picture says so at the button, inside the viewer, and raises no corner card", async () => {
	const picture = { hash: "h1", mime: "image/png", width: 10, height: 10, bytes: 3, origin: "browser" };
	const source = {
		load: async () => "blob:x",
		read: async () => new Blob(["a"], { type: "image/png" }),
		open() {},
	};
	app = mount(Harness, { target: document.body, props: { source, all: [{ picture }] } });
	flushSync();
	const viewer = document.querySelector(".viewer");
	const button = [...viewer.querySelectorAll("header button")].find(
		(b) => b.getAttribute("aria-label") === "Copy",
	);
	button.click();
	await until(() => document.querySelector("[data-said]"), "the words at the button");
	const said = document.querySelector("[data-said]");
	expect(said.textContent).toContain("Picture copied");
	expect(viewer.contains(said)).toBe(true);
	expect(corner).toEqual([]);
});
