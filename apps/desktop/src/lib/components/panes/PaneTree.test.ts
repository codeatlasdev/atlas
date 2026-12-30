// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Incident (#1439, menu sweep): after splits, "Close all" crashed the workbench with `undefined is not an object
// (evaluating 't.layout.first')`. With native swipe on (macOS), `pushZones()` asked every zone `can()` inside the
// effect that called it, so each tab group's effect also depended on every other group's tabs. A change of those tabs
// then ran `can()` mid-flush, before `PaneTree` had dropped the collapsed branch: it read through a node that was gone.
import "../../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

const pushes = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "swipe_native") return true;
		if (cmd === "swipe_zones") pushes.push(args.zones);
		return null;
	},
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async () => () => {},
	emit: async () => {},
}));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"Tooltip",
);
const realHost = await import("#lib/host.ts");
await mockModule("#lib/host.ts", () => ({
	...realHost,
	host: { ...realHost.host, ptyKill: async () => {} },
}));
await mockModule("#lib/components/panes/TerminalPane.svelte", async () => ({
	default: (await import("../../../../test/StandIn.svelte")).default,
}));
await mockModule("#lib/panel/Panel.svelte", async () => ({
	default: (await import("../../../../test/PanelStub.svelte")).default,
}));
// Dynamic on purpose: test/setup.ts registers the Svelte loader and the mocks above must exist before these load.
const { flushSync, mount, unmount } = await import("svelte");
const swipe = await import("#lib/shell/nativeSwipe.ts");
const { ws, leaves } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: PaneTreeHarness } = await import("../../../../test/PaneTreeHarness.svelte");

const saved = { ...ws.doc };
const hadTauri = "__TAURI_INTERNALS__" in window;
window.__TAURI_INTERNALS__ ??= {};
let app;
const target = document.createElement("div");
document.body.append(target);
afterAll(() => {
	if (app) unmount(app);
	target.remove();
	swipe.stopNativeSwipe();
	if (!hadTauri) delete window.__TAURI_INTERNALS__;
	Object.assign(ws.doc, saved);
});

const groups = () => leaves(ws.doc.layouts.w).map((id) => ws.group(id));
let n = 0;
const terminal = (g) => ws.openTab("w", { kind: "terminal", label: "t", pty: `p${++n}` }, groups()[g].id);
/** Render, and wait for the swipe zones: each group registers its own once the native engine answered. */
const settle = async () => {
	flushSync();
	await until(() => swipe.swipeDebug().entries === groups().length, "every tab group's swipe zone");
	flushSync();
};
const split = async (g, dir) => {
	terminal(g);
	await settle();
	ws.split(groups()[g].id, dir, groups()[g].activeTab);
	await settle();
};

test("closing every tab of a split leaves the other panes working", async () => {
	swipe.stopNativeSwipe(); // a file before this one may have asked, outside Tauri, and the answer is kept
	await swipe.initNativeSwipe();
	Object.assign(ws.doc, {
		tabs: [],
		groups: [],
		layouts: {},
		focusedGroup: {},
		bottomGroup: {},
		closed: {},
	});
	ws.doc.worktrees = [{ id: "w", repoId: "r", path: "/tmp/w", name: "w", isMain: true }];
	ws.select("w");
	app = mount(PaneTreeHarness, { target, props: { id: "w" } });
	await settle();
	await split(0, "h");
	await split(1, "v");
	await split(0, "v");
	terminal(1);
	await settle();

	for (const id of [...groups()[3].order]) ws.closeTab(id);
	await settle();

	expect(groups()).toHaveLength(3);
	const onScreen = [...target.querySelectorAll("[role=tablist]")].map(
		(l) => l.querySelectorAll("[role=tab]").length,
	);
	expect(onScreen).toEqual(groups().map((g) => g.order.length));
});

// Incident (#1439, agent walk): in a linked worktree the header and its Start acted on that worktree, while the Panel
// under them showed the main checkout's path and services.
test("the Panel of a linked worktree shows that worktree's own project", async () => {
	const projects = store.projects;
	store.projects = [
		{ id: "shop", name: "shop", root: "/code/shop" },
		{ id: "fix", name: "shop-fix", root: "/code/shop-fix", parent: "shop" },
	];
	Object.assign(ws.doc, {
		tabs: [],
		groups: [],
		layouts: {},
		focusedGroup: {},
		bottomGroup: {},
		closed: {},
	});
	ws.doc.worktrees = [{ id: "fix", repoId: "shop", path: "/code/shop-fix", name: "shop-fix" }];
	ws.select("fix");
	if (app) unmount(app);
	app = mount(PaneTreeHarness, { target, props: { id: "fix" } });
	flushSync();
	await until(() => target.querySelector("[data-stub=panel]"), "the Panel to load");
	expect(target.querySelector("[data-stub=panel]").textContent).toBe("/code/shop-fix");
	store.projects = projects;
});

test("right-click on a tab offers that tab's actions, and Close closes it", async () => {
	Object.assign(ws.doc, {
		tabs: [],
		groups: [],
		layouts: {},
		focusedGroup: {},
		bottomGroup: {},
		closed: {},
	});
	ws.doc.worktrees = [{ id: "m", repoId: "r", path: "/tmp/m", name: "m", isMain: true }];
	ws.select("m");
	const first = ws.openTab("m", {
		kind: "editor",
		label: "a.ts",
		path: "a.ts",
	});
	ws.openTab("m", { kind: "editor", label: "b.ts", path: "b.ts" });
	if (app) unmount(app);
	app = mount(PaneTreeHarness, { target, props: { id: "m" } });
	flushSync();

	const tab = [...target.querySelectorAll("[role=tab]")].find((t) => t.textContent.includes("a.ts"));
	tab.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
	const items = () => [...document.querySelectorAll("[role=menu][data-state=open] [role=menuitem]")];
	await until(() => items().length, "the tab's menu");
	const close = items().find((i) => i.textContent.trim() === "Close");
	expect(items().map((i) => i.textContent.trim())).toContain("Close others");
	close.click();
	await until(() => !ws.tabsOf("m").some((t) => t.path === "a.ts"), "the tab to close");
	expect(ws.tab(first.id)).toBeUndefined();
	expect(ws.tabsOf("m").map((t) => t.path)).toContain("b.ts");
});

test("a double click on a tab opens its name ready to type in", () => {
	const tab = [...target.querySelectorAll("[role=tab]")].find((t) => t.textContent.includes("b.ts"));
	// A tab takes the focus when it is pressed.
	tab.focus();
	tab.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
	flushSync();
	const name = tab.querySelector("input");
	expect(document.activeElement === name).toBe(true);
	name.value = "cart";
	name.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
	flushSync();
	expect(tab.textContent).toContain("cart");
});
