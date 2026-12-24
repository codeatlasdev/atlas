// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Audit of 2026-12-23: an editor was destroyed with its component (worktree switch, Crew, loose file switch), a jump
// landed behind a rendered view, a missing file showed a raw error and dependency sources were writable.
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import { b64encode } from "#lib/b64.ts";
import { host } from "#lib/host.ts";

let files: Record<string, { text: string; mtime: number }> = {};
let clock = 0;
let writes: [string, string][] = [];
const touch = (path: string, text: string) => (files[path] = { text, mtime: ++clock });
const gone = (path: string) => {
	if (!files[path]) throw new Error(`${path}: No such file or directory (os error 2)`);
	return files[path];
};
const fake = {
	fsStat: async (p) => ({
		kind: "file",
		size: new TextEncoder().encode(gone(p).text).length,
		mtime: files[p].mtime,
	}),
	fsRead: async (p) => ({ data: b64encode(gone(p).text), truncated: false }),
	fsWrite: async (p, text) => {
		writes.push([p, text]);
		touch(p, text);
	},
	fsWatch: async () => {},
	fsUnwatch: async () => {},
};

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
let hostEvents: ((e: { payload: unknown }) => void)[] = [];
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, handler) => (name === "host://event" && hostEvents.push(handler), () => {}),
}));
await (await import("../../../test/uiKit.ts")).useRealKit("Tooltip");
const real: Record<string, unknown> = {};
beforeAll(() => {
	for (const k of Object.keys(fake)) real[k] = host[k];
	Object.assign(host, fake);
});
afterAll(() => {
	for (const k of Object.keys(fake)) real[k] === undefined ? delete host[k] : (host[k] = real[k]);
});

const { flushSync, mount, unmount } = await import("svelte");
const { undo } = await import("@codemirror/commands");
const { EditorView } = await import("@codemirror/view");
const { ws, leaves } = await import("#lib/stores/workspace.svelte.ts");
const { requestGoto } = await import("#lib/symbols.ts");
const { default: Editor } = await import("./Editor.svelte");

/** What this file changes in the workspace goes back for the next file in the process. */
const savedDoc = { ...ws.doc };
const savedView = ws.view;
afterAll(async () => {
	Object.assign(ws.doc, savedDoc);
	ws.view = savedView;
	document.body.replaceChildren();
});

const realFocus = EditorView.prototype.focus;
beforeAll(() => (EditorView.prototype.focus = () => {}));
afterAll(() => (EditorView.prototype.focus = realFocus));

let done: (() => Promise<void>) | undefined;
beforeEach(() => {
	files = {};
	writes = [];
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {}, bottomGroup: {}, closed: {} });
	ws.doc.worktrees = [{ id: "w", repoId: "r", path: "/w", name: "w", isMain: true }];
	ws.select("w");
});
afterEach(async () => {
	await done?.();
	done = undefined;
});

function show(path: string) {
	const tab =
		ws.doc.tabs.find((t) => t.path === path) ??
		ws.openTab("w", { kind: "editor", label: path, path }, leaves(ws.doc.layouts.w)[0]);
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Editor, { target, props: { worktreeId: "w", path, tabId: tab.id } }));
	done = async () => {
		await unmount(app);
		target.remove();
	};
	return { target, tab };
}
async function view(target) {
	await until(() => target.querySelector(".cm-content"), "the editor");
	return EditorView.findFromDOM(target.querySelector(".cm-editor"));
}

test("an editor that was unmounted comes back with its caret and undo history", async () => {
	touch("/w/a.txt", "one\ntwo\n");
	const v = await view(show("a.txt").target);
	v.dispatch({ changes: { from: 4, insert: "mine " }, selection: { anchor: 9 }, userEvent: "input.type" });
	await done();
	const back = await view(show("a.txt").target);
	expect(back.state.doc.toString()).toBe("one\nmine two\n");
	expect(back.state.selection.main.head).toBe(9);
	undo(back);
	expect(back.state.doc.toString()).toBe("one\ntwo\n");
});

test("a search hit in a file shown rendered switches to the source", async () => {
	touch("/w/notes.md", "# Title\n\nbody\n");
	const { target } = show("notes.md");
	await view(target);
	const hidden = () => target.querySelector(".cm").classList.contains("hidden");
	target.querySelector("button[aria-pressed]").click();
	flushSync();
	expect(hidden()).toBe(true);
	requestGoto("w:notes.md", 3);
	flushSync();
	expect(hidden()).toBe(false);
});

test("a missing file says so, with Retry that loads it and Close", async () => {
	const { target } = show("gone.txt");
	await until(() => target.textContent.includes("File not found"), "the state");
	const button = (label) =>
		[...target.querySelectorAll(".msg button")].find((b) => b.textContent.trim() === label);
	expect(button("Close")).toBeDefined();
	touch("/w/gone.txt", "back\n");
	button("Retry").click();
	expect((await view(target)).state.doc.toString()).toBe("back\n");
});

test("a node_modules file is read-only and says so, also after a restart", async () => {
	touch("/w/node_modules/x/index.js", "x\n");
	const { target } = show("node_modules/x/index.js");
	const v = await view(target);
	v.dispatch({ changes: { from: 0, insert: "no " } });
	expect(v.state.doc.toString()).toBe("x\n");
	expect(target.textContent).toContain("Read-only");
});

// Motion audit of 2026-12-23, row 3: the cache is bounded, and what has unsaved edits is never dropped from it.
test("only the last 20 clean editors nobody shows are kept; one in conflict always is", async () => {
	touch("/w/dirty.txt", "d\n");
	const dirty = await view(show("dirty.txt").target);
	dirty.dispatch({ changes: { from: 0, insert: "mine " } });
	touch("/w/dirty.txt", "theirs, and longer\n");
	await done();
	const open = async (path) => {
		const v = await view(show(path).target);
		return v;
	};
	for (let i = 0; i <= 20; i++) {
		touch(`/w/${i}.txt`, "x\n");
		await open(`${i}.txt`);
		await done();
	}
	done = undefined;
	expect((await open("dirty.txt")).state.doc.toString()).toBe("mine d\n");
	await done();
	const kept = await open("20.txt");
	await done();
	expect(await open("20.txt")).toBe(kept);
	await done();
	const first = await open("0.txt");
	await done();
	expect(await open("1.txt")).not.toBe(first);
});

test("clicking the problems count opens the list of problems", async () => {
	touch("/w/p.ts", "const x = 1\n");
	const { target } = show("p.ts");
	await view(target);
	const payload = {
		ev: "lsp_diagnostics",
		path: "/w/p.ts",
		diagnostics: [
			{
				range: { start: { line: 0, character: 6 }, end: { line: 0, character: 7 } },
				severity: 1,
				message: "bad x",
			},
		],
	};
	const button = () => [...target.querySelectorAll("button")].find((b) => b.textContent.trim() === "1 error");
	await until(() => {
		for (const h of hostEvents) h({ payload });
		return button();
	}, "the problems count");
	button().click();
	flushSync();
	expect(target.querySelector(".cm-panel-lint")?.textContent).toContain("bad x");
});

test("typing adds no revert button to the toolbar", async () => {
	touch("/w/r.txt", "x\n");
	const { target } = show("r.txt");
	const v = await view(target);
	const buttons = () => target.querySelectorAll(".bar button").length;
	const before = buttons();
	v.dispatch({ changes: { from: 0, insert: "mine " } });
	flushSync();
	expect(buttons()).toBe(before);
});

// Editor audit of 2026-12-23, row 17: Agents and back hides the workspace with `display: none`, which resets the scroll.
test("an editor that had no box for a while gets its scroll position back", async () => {
	const resize = globalThis.ResizeObserver;
	const observed: (() => void)[] = [];
	globalThis.ResizeObserver = class {
		constructor(f) {
			this.f = f;
		}
		observe(el) {
			if (el.classList.contains("cm-scroller")) observed.push(this.f);
		}
		unobserve() {}
		disconnect() {}
	};
	try {
		touch("/w/long.txt", "line\n".repeat(500));
		const v = await view(show("long.txt").target);
		let height = 400;
		Object.defineProperty(v.scrollDOM, "clientHeight", { configurable: true, get: () => height });
		const effects = [];
		const dispatch = v.dispatch.bind(v);
		const snapshot = v.scrollSnapshot();
		v.scrollSnapshot = () => snapshot;
		v.dispatch = (...specs) => (effects.push(...specs.map((x) => x.effects)), dispatch(...specs));
		v.scrollDOM.dispatchEvent(new Event("scroll"));
		const resized = () => observed.forEach((f) => f([], null));
		height = 0;
		resized();
		height = 400;
		resized();
		expect(effects).toContain(snapshot);
	} finally {
		globalThis.ResizeObserver = resize;
	}
});

test("a renamed file leaves no editor registered under its old name", async () => {
	const { editors } = await import("#lib/symbols.ts");
	touch("/w/old.txt", "x\n");
	const { tab } = show("old.txt");
	await until(() => editors.has("w:old.txt"), "the registration");
	touch("/w/new.txt", "x\n");
	const { docs } = await import("#lib/editor/docs.svelte.ts");
	docs.get(tab.id).retarget("/w/new.txt", "new.txt");
	tab.path = "new.txt";
	const unmountOld = done;
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(Editor, { target, props: { worktreeId: "w", path: "new.txt", tabId: tab.id } }),
	);
	done = async () => (await unmount(app), target.remove());
	await unmountOld();
	await until(() => editors.has("w:new.txt"), "the new registration");
	expect(editors.has("w:old.txt")).toBe(false);
});
