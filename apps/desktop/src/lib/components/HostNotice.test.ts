// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { inLocale } from "../../../test/locale.ts";
import { tauriMock } from "../../../test/tauri.ts";

// What hostd's `info` says of a part that is off (`atlas_host::care`), read where the person would look for it.
let info = {};
const heard = {};
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => info }));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, cb) => {
		(heard[name] ??= []).push(cb);
		return () => {};
	},
}));

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: HostNotice } = await import("./HostNotice.svelte");

let done;
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});

const settle = async () => {
	for (let i = 0; i < 5; i++) await tick();
	await new Promise((r) => setTimeout(r, 0));
	flushSync();
};
async function show(part, reply) {
	info = reply;
	const app = flushSync(() => mount(HostNotice, { target: document.body, props: { part } }));
	done = () => unmount(app);
	await settle();
	return document.body.textContent.replace(/\s+/g, " ").trim();
}
const off = (part, code) => ({ parts_off: [{ part, code, detail: "" }] });

for (const [tag, gone, back] of [
	["en", "Crew is off", "atlas hostd --upgrade"],
	["pt-BR", "O Crew está desligado", "atlas hostd --upgrade"],
]) {
	test(`a part that is off is named with how to bring it back (${tag})`, async () => {
		await inLocale(tag, async () => {
			const text = await show("crew", off("crew", "panic"));
			expect(text).toContain(gone);
			expect(text).toContain(back);
		});
	});
}

test("another part being off says nothing here, and a crash loop brings it back by itself", async () => {
	expect(await show("chat", off("crew", "panic"))).toBe("");
	done();
	done = undefined;
	const text = await show("phone", off("phone", "crash_loop"));
	expect(text).toContain("comes back by itself");
	expect(text).not.toContain("--upgrade");
});

// Seen in the real app: a card in the corner covered the line, and "nothing new is saved" could not be read.
// Seen in the real app: the line lay over the chat's Send button.
test("the disk line takes a row from the window while it is there, and gives it back", async () => {
	const css = document.documentElement.style;
	const real = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
	Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 31 });
	try {
		await show("crew", off("crew", "panic"));
		expect(css.getPropertyValue("--bottom-line")).toBe("");
		done();
		await show("disk", { unwritable: { at_ms: 1, error: "full" } });
		expect(css.getPropertyValue("--bottom-line")).toBe("31px");
	} finally {
		Object.defineProperty(HTMLElement.prototype, "offsetHeight", real);
	}
	done();
	done = undefined;
	expect(css.getPropertyValue("--bottom-line")).toBe("");
});

test("the disk line keeps its place in the corner: the cards stand above it", async () => {
	const { CORNER_ID } = await import("#lib/shell/cornerStack.ts");
	const column = Object.assign(document.createElement("div"), { id: CORNER_ID });
	document.body.append(column);
	const real = HTMLElement.prototype.getBoundingClientRect;
	HTMLElement.prototype.getBoundingClientRect = () =>
		new DOMRect(innerWidth - 436, innerHeight - 60, 420, 44);
	try {
		await show("disk", { unwritable: { at_ms: 1, error: "full" } });
		expect(parseInt(column.style.getPropertyValue("--corner-lift"))).toBeGreaterThanOrEqual(60);
	} finally {
		HTMLElement.prototype.getBoundingClientRect = real;
	}
	done();
	done = undefined;
	expect(column.style.getPropertyValue("--corner-lift")).toBe("0px");
});

test("an unwritable disk is told, and goes away when hostd says it is over", async () => {
	expect(await show("disk", { unwritable: { at_ms: 1, error: "full" } })).toContain("cannot write");
	info = {};
	for (const cb of heard["host://event"] ?? []) cb({ payload: { ev: "hostd_health" } });
	await settle();
	expect(document.body.textContent.trim()).toBe("");
});
