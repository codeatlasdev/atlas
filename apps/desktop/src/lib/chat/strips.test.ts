// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import Strips from "./Strips.svelte";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
await (await import("../../../test/uiKit.ts")).useRealKit("Button");
// Dynamic on purpose: the Svelte loader of test/setup.ts must be registered first.
const { flushSync, mount, unmount } = await import("svelte");

const saved = globalThis.IntersectionObserver;
let watching;
globalThis.IntersectionObserver = class {
	constructor(tell) {
		this.tell = tell;
		watching = this;
		this.rows = [];
	}
	observe(row) {
		this.rows.push(row);
	}
	disconnect() {}
};
const chat = document.body.appendChild(document.createElement("div"));
chat.dataset.chat = "";
chat.innerHTML = '<div data-child="a"></div><div data-child="b"></div>';
let app;
afterAll(() => {
	if (app) void unmount(app);
	chat.remove();
	globalThis.IntersectionObserver = saved;
});

// Alpha.36: the rows of the helpers, "waiting for …" and "2 running" said the same work three times.
test("the count is not said while the rows it counts are on screen", () => {
	const child = (id) => ({ id, kind: "child", name: id, state: "running", startedAt: 0 });
	app = mount(Strips, { target: chat, props: { running: [child("a"), child("b")] } });
	flushSync();
	const count = () => chat.querySelector(".count");
	const see = (on) => {
		watching.tell(watching.rows.map((target) => ({ target, isIntersecting: on(target.dataset.child) })));
		flushSync();
	};
	see((id) => id === "a");
	expect(count().classList.contains("repeated")).toBe(false);
	see(() => true);
	expect(count().classList.contains("repeated")).toBe(true);
});
