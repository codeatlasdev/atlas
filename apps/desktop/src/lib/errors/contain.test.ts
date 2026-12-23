// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The sidebar card of 2026-12-23: only `https://svelte.dev/e/each_key_duplicate`, under the traffic lights, a Retry that
// could not help, nothing in the log, and the card stayed when the panel changed.
const invoked = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => (invoked.push([cmd, args]), null),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

await (await import("../../../test/uiKit.ts")).useRealKit("Button");
const { flushSync, mount, unmount } = await import("svelte");
const { errors } = await import("./errors.svelte.ts");
const { crumbs } = await import("./breadcrumbs.ts");
const { m } = await import("#lib/i18n/m.ts");
const { default: Harness } = await import("../../../test/ContainHarness.svelte");
const { default: LazyHarness } = await import("../../../test/LazyOpenHarness.svelte");
const { default: RichView } = await import("#lib/viewers/rich/RichView.svelte");

let done;
const quiet = console.error;
beforeEach(() => {
	console.error = () => {};
	invoked.length = 0;
	errors.crashing.probe = true;
});
afterAll(() => {
	errors.toasts = [];
	errors.current = null;
});
afterEach(() => {
	console.error = quiet;
	done?.();
	done = undefined;
	delete errors.crashing.probe;
	document.body.innerHTML = "";
});

const text = () => document.body.textContent.replace(/\s+/g, " ");
const buttons = () => [...document.body.querySelectorAll("button")].map((b) => b.textContent.trim());
const button = (label) =>
	[...document.body.querySelectorAll("button")].find((b) => b.textContent.trim() === label);
const until = async (cond, what) => {
	for (let i = 0; i < 100; i++) {
		flushSync();
		if (cond()) return;
		await new Promise((r) => setTimeout(r, 10));
	}
	throw new Error(`timed out waiting for ${what}\n${document.body.innerHTML}`);
};
async function open(props = {}) {
	const target = document.body.appendChild(document.createElement("div"));
	const app = mount(Harness, { target, props });
	done = () => unmount(app);
	await until(() => text().includes("Source control") || document.querySelector("[role=alert]"), "the card");
	await until(() => document.querySelector("[role=alert] button"), "the card's buttons");
	return app;
}

test("a crash is written to the app log and the breadcrumbs, naming the view and the file", async () => {
	await open();
	const logged = invoked.find(([c]) => c === "diag_frontend_error");
	expect(logged?.[1].place).toBe("Source control status");
	expect(logged?.[1].message).toContain("Debug crash");
	expect(crumbs.snapshot().at(-1).text).toContain("Source control");
});

test("the technical line is under Details, not on the card", async () => {
	await open();
	expect(text()).not.toContain("Debug crash");
	button(m.common_details()).click();
	await until(() => text().includes("Debug crash"), "the details");
});

test("a card goes away when what it was showing changes", async () => {
	const app = await open();
	delete errors.crashing.probe;
	app.show("two");
	await until(() => text().includes("content") && !document.querySelector("[role=alert]"), "the view again");
});

test("when the same error comes back after Retry, a recovery that works comes first", async () => {
	let closed = 0;
	await open({ close: () => closed++ });
	expect(buttons()[0]).toBe(m.common_action_retry());
	button(m.common_action_retry()).click();
	await until(() => buttons()[0] === m.errors_panel_close_tab(), "the recovery first");
	expect(buttons().filter((b) => b === m.errors_panel_close_tab())).toHaveLength(1);
	button(m.errors_panel_close_tab()).click();
	expect(closed).toBe(1);
});

test("in a column that holds the title band, the card sits below a strip that still drags the window", async () => {
	await open({ titlebar: true });
	const strip = document.querySelector("[data-tauri-drag-region]");
	expect(strip).not.toBeNull();
	expect(
		strip.compareDocumentPosition(document.querySelector("[role=alert]")) & Node.DOCUMENT_POSITION_FOLLOWING,
	).toBeTruthy();
});

// Settings, Create PR and every other lazy dialog had no boundary: a throw froze the window.
test("a dialog that crashes shows its own card, which closes, and opening it again renders it", async () => {
	const app = mount(LazyHarness, { target: document.body.appendChild(document.createElement("div")) });
	done = () => unmount(app);
	await until(() => button(m.errors_panel_close_tab()), "the card");
	expect(text()).toContain("the app");
	button(m.errors_panel_close_tab()).click();
	await until(() => !document.querySelector("[role=alert]"), "no card");
	delete errors.crashing.probe;
	app.open(false);
	flushSync();
	app.open(true);
	await until(() => text().includes("the dialog"), "the dialog again");
});

// The rich view is the default and the source toggle was inside the crashed boundary: the file could never be read.
test("a rich view that crashes offers the source", async () => {
	let source = 0;
	const ctx = {
		path: "a/package.json",
		size: 1,
		toSource: () => source++,
		get text() {
			throw new Error("boom");
		},
	};
	const app = mount(RichView, {
		target: document.body.appendChild(document.createElement("div")),
		props: { view: "package-json", ctx },
	});
	done = () => unmount(app);
	await until(() => button(m.viewers_devops_open_as_source()), "the way to the source");
	button(m.viewers_devops_open_as_source()).click();
	expect(source).toBe(1);
});
