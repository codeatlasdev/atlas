// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Editor audit of 2026-12-23, rows 1, 2, 3, 6, 7 and 9: the real session and CodeMirror view over a fake disk.
import "../../../test/setup.ts";
import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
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
	fsWatch: async (_dir, id) => void watchIds.push(id),
	fsUnwatch: async () => {},
};

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
/** `listen` handlers, so the test can play the host's watcher. */
let listeners: ((e: { payload: unknown }) => void)[] = [];
let watchIds: string[] = [];
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (_name, handler) => (listeners.push(handler), () => {}),
}));
await (await import("../../../test/uiKit.ts")).installUiKit();
const real: Record<string, unknown> = {};
beforeAll(() => {
	for (const k of Object.keys(fake)) real[k] = host[k];
	Object.assign(host, fake);
});
afterAll(() => {
	for (const k of Object.keys(fake)) real[k] === undefined ? delete host[k] : (host[k] = real[k]);
});

const { undo } = await import("@codemirror/commands");
const { indentUnit } = await import("@codemirror/language");
const { openSearchPanel, searchPanelOpen } = await import("@codemirror/search");
const { EditorView } = await import("@codemirror/view");
const { EditorSession } = await import("./EditorSession.svelte.ts");
const { prefs } = await import("#lib/stores/prefs.svelte.ts");

const ABS = "/w/a.ts";
afterAll(() => document.body.replaceChildren());
beforeEach(() => {
	files = {};
	writes = [];
	listeners = [];
	watchIds = [];
});

/** Someone else wrote the file and the watcher said so. */
async function writtenByOthers(s, text: string) {
	touch(s.abs, text);
	const payload = { ev: "fs_event", id: watchIds.at(-1), paths: [s.abs] };
	for (const l of listeners) l({ payload });
	await until(() => doc(s) === text, "the reload");
}

async function open(text: string, path = ABS) {
	touch(path, text);
	const s = new EditorSession(path, path.slice(3), "/w", {
		extensions: () => [],
		onChange: () => {},
		onConflict: () => {},
	});
	const plan = await s.read(1_000_000, new AbortController().signal);
	const parent = document.createElement("div");
	document.body.append(parent);
	s.mount(parent, plan);
	return s;
}
const doc = (s) => s.view.state.doc.toString();

test("undo after an external edit takes back the user's typing, never the other change", async () => {
	const s = await open("one\ntwo\nthree\n");
	s.view.dispatch({ changes: { from: 0, insert: "mine " }, userEvent: "input.type" });
	await s.save();
	await writtenByOthers(s, "mine one\ntwo\nAGENT\n");
	undo(s.view);
	expect(doc(s)).toBe("one\ntwo\nAGENT\n");
	await s.dispose();
});

test("a reload keeps every caret on its own line, also between two far edits", async () => {
	const s = await open("a\nbbbb\ncccc\ndddd\ne\n");
	const { EditorSelection } = await import("@codemirror/state");
	s.view.dispatch({
		selection: EditorSelection.create([EditorSelection.cursor(9), EditorSelection.cursor(14)]),
	});
	await writtenByOthers(s, "a new first line\nbbbb\ncccc\ndddd\nand a longer last one\n");
	const at = s.view.state.selection.ranges.map((r) => {
		const l = s.view.state.doc.lineAt(r.head);
		return [l.text, r.head - l.from];
	});
	expect(at).toEqual([
		["cccc", 2],
		["dddd", 2],
	]);
	await s.dispose();
});

test("closing never recreates a deleted file, clean or edited", async () => {
	const clean = await open("one\n");
	delete files[ABS];
	await clean.dispose();
	const edited = await open("one\n");
	edited.view.dispatch({ changes: { from: 0, insert: "mine " } });
	delete files[ABS];
	await edited.dispose();
	expect(writes).toEqual([]);
});

test("the deleted banner's Save is what brings the file back", async () => {
	const s = await open("one\n");
	delete files[ABS];
	await s.save();
	expect(writes).toEqual([]);
	await s.recreate();
	expect(writes).toEqual([[ABS, "one\n"]]);
	await s.dispose();
});

test("the wrap toggle turns wrap off while the preference has it on", async () => {
	const was = prefs.value.editor;
	prefs.value.editor = { ...was, word_wrap: true };
	try {
		const s = await open("x\n");
		const wraps = () => s.view.contentDOM.classList.contains("cm-lineWrapping");
		expect(wraps()).toBe(true);
		s.setWrap(false);
		expect(wraps()).toBe(false);
		await s.dispose();
	} finally {
		prefs.value.editor = was;
	}
});

test("Tab uses the file's own indentation, and a status bar choice survives a preference change", async () => {
	const s = await open("a:\n\tb\n\tc\n");
	expect(s.view.state.facet(indentUnit)).toBe("\t");
	s.applyPrefs();
	expect(s.view.state.facet(indentUnit)).toBe("\t");
	s.setIndent("space", 2);
	s.applyPrefs();
	expect(s.view.state.facet(indentUnit)).toBe("  ");
	await s.dispose();
});

test("Escape in the find field closes the panel", async () => {
	const s = await open("x\n");
	openSearchPanel(s.view);
	const field = s.view.dom.querySelector(".cm-find input");
	field.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
	expect(searchPanelOpen(s.view.state)).toBe(false);
	await s.dispose();
});
