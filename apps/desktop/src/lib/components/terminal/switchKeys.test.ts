// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import { resolve } from "node:path";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// A terminal that is being replaced stays on screen for a moment (`native/handover.ts`): what is typed right after a
// switch must never reach it, or a command runs in the wrong program.
/** The tab each key was sent to. */
let typed: string[] = [];
/** What `term_open` of a tab does: the native view is there, never arrives, or cannot be made. */
let opening: Record<string, "late" | "fails"> = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "term_key") typed.push(args.tab);
		if (cmd === "term_open" && opening[args.tab] === "late") await new Promise(() => {});
		if (cmd === "term_open" && opening[args.tab] === "fails") throw "no surface";
		return cmd === "swipe_native" ? false : cmd === "term_list" ? [] : null;
	},
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();
await mockModule(
	resolve(import.meta.dir, "../../stores/theme.svelte.ts"),
	() => ({ themes: { terminal: { fg: "#ffffff", bg: "#000000" }, current: null } }),
	{ real: false },
);
const { host } = await import("#lib/host.ts");
const realHost = {};
const fakeHost = { ptyAttach: async () => {}, ptyDetach: async () => {}, ptyKill: async () => {} };
beforeAll(() => {
	for (const k of Object.keys(fakeHost)) realHost[k] = host[k];
	Object.assign(host, fakeHost);
});

const { flushSync, mount, unmount } = await import("svelte");
const { ws, leaves } = await import("#lib/stores/workspace.svelte.ts");
const { startNativeFocus } = await import("#lib/native/focus.ts");
const { allNativeSurfaces } = await import("#lib/native/surface.ts");
const { BOUND_MS } = await import("#lib/native/handover.ts");
const { default: Spaces } = await import("../../../../test/SpacesKeysHarness.svelte");

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
let app;
let stopFocus;
const target = document.createElement("div");
afterAll(() => {
	Object.assign(host, realHost);
	ws.doc.selected = null;
});

const terminal = (w: string, pty: string) => {
	ws.ptys[pty] = { id: pty };
	return ws.openTab(w, { kind: "terminal", label: pty, pty }, leaves(ws.doc.layouts[w])[0]);
};
const sink = (t) => document.getElementById(`term-${t.id}`);
/** Enter, in whatever holds the keyboard now, as the user types it. */
function press() {
	typed = [];
	flushSync();
	document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
	return typed;
}
/** A click on a terminal, so the page's focus rule holds a claim on it, as when the user was typing there. */
const clickOn = (t) =>
	sink(t).parentElement.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));

let old;
let other;
let elsewhere;
beforeEach(async () => {
	stopFocus?.();
	if (app) await unmount(app);
	target.remove();
	target.innerHTML = "";
	document.body.append(target);
	opening = {};
	for (const w of ["w1", "w2"]) {
		delete ws.doc.layouts[w];
		ws.doc.tabs = ws.doc.tabs.filter((t) => t.worktreeId !== w);
		ws.doc.worktrees = [
			...ws.doc.worktrees.filter((x) => x.id !== w),
			{ id: w, repoId: w, path: `/tmp/${w}` },
		];
		ws.ensureLayout(w);
		// the pinned Panel every worktree has: made now, or the first `select` makes it and puts it in front
		ws.ensurePanel(w);
	}
	ws.ptysKnown = true;
	ws.view = "worktree";
	ws.doc.selected = "w1";
	other = terminal("w1", "other");
	old = terminal("w1", "old");
	elsewhere = terminal("w2", "elsewhere");
	ws.activate(elsewhere.id);
	ws.activate(old.id);
	app = mount(Spaces, { target, props: { ids: ["w1", "w2"] } });
	stopFocus = startNativeFocus({ surfaces: allNativeSurfaces });
	await until(() => sink(old) && sink(elsewhere), "the terminals");
	await until(() => document.activeElement === sink(old), "the keyboard in the old terminal");
});

const switches = {
	"tab switch": () => (ws.activate(other.id), other),
	"project switch": () => (ws.select("w2"), elsewhere),
	split: () => (ws.split(old.groupId, "h", other.id), other),
	close: () => (ws.closeTab(old.id, true, true), other),
};

for (const [name, run] of Object.entries(switches)) {
	for (const view of ["arrives", "late", "fails"]) {
		test(`${name}, the new view ${view}: keys never reach the old terminal`, async () => {
			const next = name === "project switch" ? elsewhere : other;
			if (view !== "arrives") opening[next.id] = view === "late" ? "late" : "fails";
			// the user was typing in the old terminal a moment ago, and switches with the keyboard
			clickOn(old);
			const to = run();
			const gone = (keys) => expect(keys).not.toContain(old.id);
			// a split keeps the old terminal on screen, with the new one focused: nothing for it either way
			gone(press());
			await sleep(0);
			gone(press());
			await until(() => sink(to) && document.activeElement === sink(to), "the keyboard in the new terminal");
			expect(press()).toEqual([to.id]);
			await sleep(BOUND_MS + 50);
			expect(press()).toEqual([to.id]);
		});
	}
}

test("a switch to something that is no terminal leaves the keyboard with nobody, not with the hidden terminal", async () => {
	const panel = ws.openTab("w2", { kind: "services", label: "Panel" }, leaves(ws.doc.layouts.w2)[0]);
	clickOn(old);
	ws.select("w2");
	ws.activate(panel.id);
	for (let i = 0; i < 3; i++) {
		expect(press()).toEqual([]);
		await sleep(10);
	}
});
