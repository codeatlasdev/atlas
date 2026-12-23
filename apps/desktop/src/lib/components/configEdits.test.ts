// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Flows audit of 2026-12-23, row 7: closing the Config tab dropped its unsaved edits without a word.
import "../../../test/setup.ts";
import { afterAll, beforeAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const written: string[] = [];
let refuse = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "config_schema") return "{}";
		if (cmd === "config_read") return { text: "name: a\n", path: "/w/atlas.yaml" };
		if (cmd === "config_validate") return [];
		if (cmd === "config_write") {
			if (refuse) throw new Error("disk full");
			written.push(args.text);
		}
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Dialog");

const { flushSync, mount, unmount } = await import("svelte");
const { EditorView } = await import("@codemirror/view");
const { ws, leaves } = await import("#lib/stores/workspace.svelte.ts");
const { requestClose } = await import("#lib/shell/closeTab.ts");
const { default: Config } = await import("./Config.svelte");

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

test("unsaved atlas.yaml edits survive the component and closing the tab asks first", async () => {
	ws.doc.worktrees = [{ id: "w", repoId: "r", path: "/w", name: "w", isMain: true }];
	ws.select("w");
	const tab = ws.openTab("w", { kind: "config", label: "Config" }, leaves(ws.doc.layouts.w)[0]);
	const show = async () => {
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(Config, { target, props: { project: { id: "w" }, tabId: tab.id } }));
		await until(() => target.querySelector(".cm-content"), "the config editor");
		return {
			view: EditorView.findFromDOM(target.querySelector(".cm-editor")),
			close: async () => (await unmount(app), target.remove()),
		};
	};
	const first = await show();
	first.view.dispatch({ changes: { from: 0, insert: "# mine\n" } });
	await first.close();
	const back = await show();
	expect(back.view.state.doc.toString()).toBe("# mine\nname: a\n");
	await back.close();

	const button = (label) =>
		[...document.querySelectorAll("[role=dialog] button")].find((b) => b.textContent.trim() === label);
	void requestClose([tab.id]);
	await until(() => button("Cancel"), "the question");
	button("Cancel").click();
	await new Promise((r) => setTimeout(r, 0));
	expect(ws.tab(tab.id)).toBeDefined();
	await until(() => !button("Cancel"), "the dialog gone");
	void requestClose([tab.id]);
	await until(() => button("Discard changes"), "the question again");
	button("Discard changes").click();
	await until(() => !ws.tab(tab.id), "the tab closed");
	expect(written).toEqual([]);
});

test("Keep writes the edited atlas.yaml and closes; a write that fails leaves the tab open", async () => {
	const tab = ws.openTab("w", { kind: "config", label: "Config" }, leaves(ws.doc.layouts.w)[0]);
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Config, { target, props: { project: { id: "w" }, tabId: tab.id } }));
	await until(() => target.querySelector(".cm-content"), "the config editor");
	EditorView.findFromDOM(target.querySelector(".cm-editor")).dispatch({
		changes: { from: 0, insert: "# kept\n" },
	});
	const button = (label) =>
		[...document.querySelectorAll("[role=dialog] button")].find((b) => b.textContent.trim() === label);
	const keep = async () => {
		await until(() => !button("Keep my version"), "no dialog");
		const closing = requestClose([tab.id]);
		await until(() => button("Keep my version"), "the question");
		button("Keep my version").click();
		await closing;
	};
	refuse = true;
	await keep();
	expect(ws.tab(tab.id)).toBeDefined();
	refuse = false;
	await keep();
	expect(written).toEqual(["# kept\nname: a\n"]);
	expect(ws.tab(tab.id)).toBeUndefined();
	await unmount(app);
	target.remove();
});
