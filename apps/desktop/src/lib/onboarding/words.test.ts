// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { m } from "#lib/i18n/m.ts";

// UX audit 2026-12: getting started items that did nothing, a tour that skipped what people get stuck on, keys that
// were in no list, hints that showed a removed shortcut.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
// Dynamic imports on purpose: the mocks above and the Svelte loader of test/setup.ts must be in place first.
await (await import("../../../test/uiKit.ts")).useRealKit("Kbd");
const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/ChecklistCornerHarness.svelte");
const { corner } = await import("#lib/shell/corner.svelte.ts");
const { onboarding } = await import("./state.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { keymap, liveShortcut } = await import("#lib/keymap.svelte.ts");
const { termFocus } = await import("#lib/stores/termFocus.svelte.ts");
const { TOUR_STEPS, terminalJump } = await import("./tour.ts");
const { surfaceKeys, surfaceUse, surfaceSheet } = await import("./surfaceKeys.ts");
const { BINDINGS } = await import("#lib/editor/keymap.ts");

let done;
afterEach(() => {
	done?.();
	done = undefined;
	corner.reset();
	store.projects = [];
	keymap.user = {};
	termFocus.on = false;
});

// Reduced motion: the card's slide would otherwise be cancelled at unmount. The next file gets the real one back.
const media = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	addEventListener() {},
	removeEventListener() {},
	media: q,
});
afterAll(() => void (window.matchMedia = media));

function card() {
	onboarding.loaded = true;
	onboarding.state = { done: true, toured: true, checklist: { done: ["project"], dismissed: false } };
	const target = document.createElement("div");
	document.body.append(target);
	const h = flushSync(() => mount(Harness, { target }));
	done = () => (unmount(h), target.remove());
	flushSync();
	return [...document.querySelectorAll('#atlas-corner [data-testid="checklist"] li button')];
}

test("with no project, steps that would do nothing are disabled and say to add one first", () => {
	ws.doc.selected = null;
	const items = card();
	const stuck = items.filter((b) => b.textContent.includes(m.onboarding_checklist_needs_project()));
	expect(stuck.map((b) => b.disabled)).toEqual([true, true, true, true]);
});

test("in a plain folder there is no stack step", () => {
	store.projects = [{ id: "f", name: "notes", kind: "folder", running: false, root: "/tmp/f" }];
	store.selected = "f";
	const items = card();
	expect(items.some((b) => b.textContent.includes(m.onboarding_checklist_item_stack()))).toBe(false);
});

test("with the stack already running, its step says so instead of doing nothing", () => {
	store.projects = [{ id: "p", name: "shop", kind: "project", running: true, root: "/tmp/p" }];
	store.selected = "p";
	const stack = card().find((b) => b.textContent.includes(m.onboarding_checklist_item_stack()));
	expect(stack.disabled).toBe(true);
	expect(stack.textContent).toContain(m.onboarding_checklist_stack_running());
});

test("the tour is at most six steps and covers the left tabs, a new tab, the way back and jump", () => {
	expect(TOUR_STEPS.length).toBeLessThanOrEqual(6);
	expect(TOUR_STEPS.map((s) => s.anchor)).toEqual([
		"sidebar",
		"left-tabs",
		"new-tab",
		"sidebar-toggle",
		"palette",
	]);
});

test("the tour and hints name the jump key of a terminal, and hide a key that was removed", () => {
	expect(terminalJump(["⌘K", "⇧⌘K"], true)).toEqual({ clear: "⌘K", jump: "⇧⌘K" });
	expect(liveShortcut("atlas::Jump", true)).toBe("⌘K");
	termFocus.on = true;
	expect(liveShortcut("atlas::Jump", true)).toBe("⇧⌘K");
	keymap.user = { "cmd-k": null, "shift-cmd-k": null };
	expect(liveShortcut("atlas::Jump", true)).toBeUndefined();
});

test("the terminal's clear, split and the editor's keys are listed and can be searched", () => {
	const groups = surfaceKeys(true);
	const terminal = groups.find((g) => g.id === "terminal").rows;
	expect(terminal.filter((r) => ["cmd-k", "cmd-d"].includes(r.stroke))).toHaveLength(2);
	const editor = groups.find((g) => g.id === "editor").rows;
	expect(editor.length).toBeGreaterThanOrEqual(BINDINGS.length);
	expect(editor.every((r) => r.label)).toBe(true);
	expect(surfaceSheet(m.surface_keys_clear(), true)[0].rows[0].keys).toEqual(["⌘K"]);
});

test("binding a command onto a key the terminal or editor uses names what it does there", () => {
	expect(surfaceUse("cmd-k", true)).toEqual({
		where: m.surface_keys_group_terminal(),
		action: m.surface_keys_clear(),
	});
	expect(surfaceUse("shift-cmd-k", true)?.action).toBe(m.surface_keys_delete_line());
	expect(surfaceUse("alt-shift-cmd-9", true)).toBeUndefined();
});
