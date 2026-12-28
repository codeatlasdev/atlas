// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import { projectsMock } from "../../../test/projectsMock.ts";

// UX audit 2026-12: keys did surprising things. ⌘K erased a terminal where the screen said "jump", ⌘L opened Logs and
// ⌘R toggled a sidebar in a browser tab, ⇧⌘R restarted a service without a word. Real command registry, keymap,
// workspace and components; only the native side is a fake.
const calls: [string, any][] = [];
let launchFails = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		calls.push([cmd, args]);
		if (cmd === "browser_pick")
			return {
				url: "http://x",
				ancestorPath: [],
				nearbyText: [],
				target: {
					selector: "#buy",
					computedStyles: {},
					attributes: {},
					rectViewport: { x: 0, y: 0, width: 1, height: 1 },
				},
			};
		if (cmd === "agent_command" && launchFails) throw new Error("no such agent");
		if (cmd === "browser_list") return [];
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));
// Dynamic imports on purpose: the module mocks above and the Svelte loader of test/setup.ts must be in place before
// these modules load, which hoisted static imports cannot do.
await (
	await import("../../../test/uiKit.ts")
).useRealKit(
	"Kbd",
	"Tooltip",
	"Spinner",
	"Button",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"TextField",
);
const { flushSync, mount, tick, unmount } = await import("svelte");
const { register, dispatchStroke, keymap, recent } = await import("../keymap.svelte.ts");
const { shellCommands } = await import("./commands.svelte.ts");
const { menuAccelerators } = await import("../menu.ts");
const { defaultKeymap, merge } = await import("../keys.ts");
const { editorOwnsKey } = await import("../editor/ownedKeys.ts");
const { palettes } = await import("./palettes.svelte.ts");
const { store } = await import("../stores/projects.svelte.ts");
const { ws } = await import("../stores/workspace.svelte.ts");
const { docks } = await import("../stores/docks.svelte.ts");
const { ask } = await import("../stores/ask.svelte.ts");
const { termFocus } = await import("../stores/termFocus.svelte.ts");
const { default: BrowserTab } = await import("../components/BrowserTab.svelte");

let unregister;
beforeAll(() => (unregister = register(shellCommands())));
afterAll(() => unregister());

let mounted = [];
const show = (component, props) => {
	const target = document.createElement("div");
	document.body.append(target);
	const c = flushSync(() => mount(component, { target, props }));
	mounted.push(() => (unmount(c), target.remove()));
	return target;
};
beforeEach(() => {
	calls.length = 0;
	launchFails = false;
	store.projects = [
		{ id: "p1", name: "shop", kind: "project", running: true, root: "/tmp/shop", parent: null },
	];
	store.selected = "p1";
	ws.doc = {
		...ws.doc,
		worktrees: [{ id: "p1", repoId: "p1", name: "shop", path: "/tmp/shop" }],
		selected: "p1",
		tabs: [],
		groups: [],
		layouts: {},
		focusedGroup: {},
	};
	ws.view = "worktree";
	keymap.user = {};
	docks.right = false;
});
afterEach(() => {
	mounted.forEach((done) => done());
	mounted = [];
	termFocus.on = false;
	palettes.jump = false;
	store.focusedService = null;
	ask.current?.resolve(false);
	ask.current = null;
});

async function browserTab() {
	ws.openTab("p1", { kind: "browser", label: "Browser", url: "http://localhost:3000" });
	const tab = ws.focusedTab("p1");
	const target = show(BrowserTab, { tab, visible: true });
	await tick();
	return { tab, target };
}

test("in a browser tab ⌘L focuses the address and ⌘R reloads the page; no Logs tab, no sidebar toggle", async () => {
	const { tab } = await browserTab();
	expect(dispatchStroke("cmd-l")).toBe(true);
	expect(document.activeElement?.id).toBe(`addr-${tab.id}`);
	expect(dispatchStroke("cmd-r")).toBe(true);
	await until(() => calls.some(([c, a]) => c === "browser_nav" && a.action === "reload"), "the page reloads");
	expect(docks.right).toBe(false);
	expect(ws.tabsOf("p1").map((t) => t.kind)).toEqual(["browser"]);
});

test("away from a browser tab ⌘R still toggles the right sidebar", () => {
	ws.openTab("p1", { kind: "services", label: "Panel" });
	dispatchStroke("cmd-r");
	expect(docks.right).toBe(true);
});

test("the menu gives ⌘L and ⌘R up in a browser tab, and shows the jump key that works in a terminal", () => {
	const keys = merge(defaultKeymap(true), {});
	const inBrowser = menuAccelerators(keys, false, true, ["cmd-l", "cmd-r"]);
	expect([inBrowser["atlas::Logs"], inBrowser["workspace::ToggleRightDock"]]).toEqual([null, null]);
	expect(menuAccelerators(keys, false, true)["atlas::Jump"]).toBe("Cmd+K");
	expect(menuAccelerators(keys, true, true)["atlas::Jump"]).toBe("Shift+Cmd+K");
});

test("⇧⌘K jumps from a terminal; a focused editor keeps it (delete line)", () => {
	expect(dispatchStroke("shift-cmd-k")).toBe(true);
	expect(palettes.jump).toBe(true);
	document.body.innerHTML = `<div class="cm-editor"><div id="e"></div></div>`;
	const e = new KeyboardEvent("keydown", { code: "KeyK", key: "K", metaKey: true, shiftKey: true });
	expect(editorOwnsKey(e, document.getElementById("e"))).toBe(true);
	document.body.innerHTML = "";
});

test("⇧⌘R asks first and names the service; nothing restarts until the answer is yes", async () => {
	store.focusedService = "api";
	store.live = { ...store.live, p1: { services: [], mode: "up" } };
	dispatchStroke("shift-cmd-r");
	await until(() => ask.current, "a question opens");
	expect(ask.current.title).toContain("api");
	const restarts = () => calls.filter(([c]) => c === "service_cmd").map(([, x]) => [x.cmd, x.service]);
	expect(restarts()).toEqual([]);
	ask.current.resolve(true);
	await until(() => restarts().length, "the service restarts after yes");
	expect(restarts()).toEqual([["restart_service", "api"]]);
});

test("a picked element survives a new session that fails to start", async () => {
	launchFails = true;
	const { target } = await browserTab();
	target.querySelector('.bar button[title*="pick" i]').click();
	await until(() => target.querySelector(".grabbed"), "the pick shows");
	target.querySelector(".grabbed [aria-haspopup]").click();
	await tick();
	flushSync();
	[...document.querySelectorAll('[role="menuitem"]')].at(-1).click();
	await until(() => calls.some(([c]) => c === "agent_command"), "the launch is tried");
	await tick();
	await tick();
	flushSync();
	expect(target.querySelector(".grabbed")).not.toBeNull();
});
