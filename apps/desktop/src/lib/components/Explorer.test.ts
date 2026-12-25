// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeAll, beforeEach, expect, mock, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { prefsMock } from "../../../test/prefsMock.ts";
import { stubLayout } from "../../../test/viewport.ts";

// Regression #308: an expanded folder rendered every child (a 5000-entry folder: 5000 rows with an inline icon each).
// The tree now windows its rows; the keyboard model (cursor by path, Home/End/arrows/fold) must reach rows that are
// not in the DOM.
let folders: Record<string, { name: string; kind: string; size: number; mtime: number }[]> = {};
const file = (name) => ({ name, kind: "file", size: 1, mtime: 0 });
const dir = (name) => ({ name, kind: "dir", size: 0, mtime: 0 });

// The folder listing is served by swapping `host`'s own methods (a plain object) for the length of this file.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await mockModule(
	"#lib/shell/ProjectIcon.svelte",
	async () => await import("../../../test/ProjectIconStub.svelte"),
	{ real: false },
);
// The tree reads the panel preferences (indent, icons); the real store loads themes through Vite-only globs.
await mockModule(
	"#lib/stores/prefs.svelte.ts",
	() => prefsMock({ project_panel: { indent_size: 12, folder_icons: true, file_icons: true } }),
	{ real: false },
);
// happy-dom does no layout (and another suite leaves a global `offsetHeight` behind): a 440px panel of 22px rows.
let restoreLayout;
beforeEach(() => (restoreLayout = stubLayout(440, 22)));
afterEach(() => restoreLayout());
// Globals this file sets go back when it ends: the next file draws on real frames (#857: a leftover `requestAnimationFrame`
// hung the tour and the agent tests that ran after a fake-timer suite).
const realFrame = globalThis.requestAnimationFrame;
const realResize = globalThis.ResizeObserver;
globalThis.ResizeObserver ??= class {
	observe() {}
	unobserve() {}
	disconnect() {}
};
globalThis.requestAnimationFrame = (f) => setTimeout(() => f(0), 0);
afterAll(() => {
	globalThis.requestAnimationFrame = realFrame;
	globalThis.ResizeObserver = realResize;
});

const { host } = await import("#lib/host.ts");
const fake = {
	// Tests below swap these two; they go back with the rest (deleting them would take them from every later file).
	fsRename: async () => {},
	fsWrite: async () => {},
	fsList: async (path) => folders[path.replace(/^\//, "")] ?? [],
	fsWatch: async () => {},
	fsUnwatch: async () => {},
};
const real = {};
beforeAll(() => {
	for (const k of Object.keys(fake)) real[k] = host[k];
	Object.assign(host, fake);
});
afterAll(() => Object.assign(host, real));
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Explorer } = await import("./Explorer.svelte");

let done;
afterEach(() => done?.());

async function open(root) {
	folders = root;
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Explorer, { target, props: { worktreeId: "w" } }));
	done = () => (unmount(app), target.remove());
	for (let i = 0; i < 6; i++) await tick();
	await new Promise((r) => setTimeout(r, 20));
	return target;
}
const rows = (t) => [...t.querySelectorAll('[role="treeitem"]')];
const names = (t) => rows(t).map((r) => r.dataset.rel);
const press = (t, key, init = {}) => {
	const el = t.querySelector('[role="tree"]');
	(document.activeElement?.closest('[role="tree"]')
		? document.activeElement
		: (rows(t)[0] ?? el)
	).dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }));
	flushSync();
};

const many = (n) => Array.from({ length: n }, (_, i) => file(`file${String(i).padStart(5, "0")}.ts`));

test("a 5000-entry folder keeps fewer than 150 rows in the DOM", async () => {
	const t = await open({ "": many(5000) });
	expect(rows(t).length).toBeGreaterThan(10);
	expect(rows(t).length).toBeLessThan(150);
	expect(names(t)[0]).toBe("file00000.ts");
});

test("End reaches the last entry, which was not rendered, and Home comes back", async () => {
	const t = await open({ "": many(5000) });
	rows(t)[0].focus();
	press(t, "End");
	for (let i = 0; i < 4; i++) await tick();
	expect(names(t)).toContain("file04999.ts");
	expect(document.activeElement?.dataset.rel).toBe("file04999.ts");
	expect(rows(t).length).toBeLessThan(150);
	press(t, "Home");
	for (let i = 0; i < 4; i++) await tick();
	expect(document.activeElement?.dataset.rel).toBe("file00000.ts");
});

test("an expanded folder's children follow it, indented, and fold away again", async () => {
	const t = await open({ "": [dir("src"), file("z.md")], src: many(3000) });
	expect(names(t)).toEqual(["src", "z.md"]);
	rows(t)[0].focus();
	press(t, "ArrowRight"); // unfold the focused folder
	for (let i = 0; i < 6; i++) await tick();
	await new Promise((r) => setTimeout(r, 20));
	expect(names(t)[0]).toBe("src");
	expect(names(t)[1]).toBe("src/file00000.ts");
	expect(rows(t).length).toBeLessThan(150);
	const pad = (el) => parseInt(el.style.paddingLeft);
	expect(pad(rows(t)[1])).toBeGreaterThan(pad(rows(t)[0]));
	press(t, "ArrowLeft");
	for (let i = 0; i < 4; i++) await tick();
	expect(names(t)).toEqual(["src", "z.md"]);
});

// Found in the audit of 2026-12-23: a look at Search or Changes and back folded the whole tree and drew a skeleton.
test("the open folders and their files are there at once when the panel comes back", async () => {
	const t = await open({ "": [dir("src"), file("a.ts")], src: [file("in.ts")] });
	rows(t)[0].click();
	for (let i = 0; i < 6; i++) await tick();
	expect(names(t)).toEqual(["src", "src/in.ts", "a.ts"]);
	done();
	const back = document.createElement("div");
	document.body.append(back);
	const app = flushSync(() => mount(Explorer, { target: back, props: { worktreeId: "w" } }));
	done = () => (unmount(app), back.remove());
	flushSync();
	expect(back.querySelector(".skel")).toBeNull();
	expect(names(back)).toEqual(["src", "src/in.ts", "a.ts"]);
});

test("a root that cannot be listed says why and can be tried again", async () => {
	const list = host.fsList;
	host.fsList = async () => {
		throw new Error("Permission denied (os error 13)");
	};
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Explorer, { target, props: { worktreeId: "denied" } }));
	done = () => (unmount(app), target.remove());
	try {
		for (let i = 0; i < 8; i++) await tick();
		flushSync();
		expect(target.querySelector(".skel")).toBeNull();
		expect(target.querySelector("[role=alert]").textContent).toContain("Permission denied");
	} finally {
		host.fsList = list;
	}
	folders = { "": [file("ok.ts")] };
	target.querySelector("[role=alert] button").click();
	for (let i = 0; i < 8; i++) await tick();
	await new Promise((r) => setTimeout(r, 20));
	expect(names(target)).toEqual(["ok.ts"]);
});

// Editor audit of 2026-12-23, row 3: a rename left the tab on the old name, and closing it wrote the old file back.
test("renaming from the tree retargets the open tabs, also those under a renamed folder", async () => {
	const { ws } = await import("#lib/stores/workspace.svelte.ts");
	const worktrees = ws.doc.worktrees;
	ws.doc.worktrees = [{ id: "w", repoId: "r", path: "/w", name: "w", isMain: true }];
	const renamed = [];
	host.fsRename = async (from, to) => void renamed.push([from, to]);
	try {
		const t = await open({ w: [dir("src")] });
		const tab = ws.openTab("w", { kind: "editor", label: "in.ts", path: "src/in.ts" });
		rows(t)[0].focus();
		press(t, "F2");
		for (let i = 0; i < 4; i++) await tick();
		const input = t.querySelector("input");
		input.value = "lib";
		input.dispatchEvent(new Event("input", { bubbles: true }));
		input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
		for (let i = 0; i < 8; i++) await tick();
		expect(renamed).toEqual([["/w/src", "/w/lib"]]);
		expect(ws.tab(tab.id).path).toBe("lib/in.ts");
	} finally {
		ws.doc.worktrees = worktrees;
	}
});

test("an empty folder can still get its first file and folder", async () => {
	for (const label of ["New file", "New folder"]) {
		const t = await open({ "": [] });
		t.querySelector(`button[aria-label="${label}"]`).click();
		flushSync();
		for (let i = 0; i < 4; i++) await tick();
		expect(t.querySelector('[role="tree"] input')).not.toBeNull();
		done();
		done = undefined;
	}
});

// Enter on a typed name threw `null is not an object` out of Svelte's flush: the input's binding read the row being
// edited after it had been committed.
test("naming a new file and pressing Enter creates it without an error", async () => {
	const written = [];
	const errors = [];
	const onError = (e) => errors.push(e.message);
	window.addEventListener("error", onError);
	host.fsWrite = async (path) => void written.push(path);
	try {
		const t = await open({ "": [] });
		t.querySelector('button[aria-label="New file"]').click();
		flushSync();
		for (let i = 0; i < 4; i++) await tick();
		const input = t.querySelector('[role="tree"] input');
		input.value = "a.ts";
		input.dispatchEvent(new Event("input", { bubbles: true }));
		input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
		for (let i = 0; i < 8; i++) await tick();
		expect(written).toEqual(["/a.ts"]);
		expect(errors).toEqual([]);
	} finally {
		window.removeEventListener("error", onError);
	}
});
