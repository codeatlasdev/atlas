// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Tooltip");

const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: SpaceDots } = await import("./SpaceDots.svelte");

// #1439: the squares under the sidebar showed initials only; finding a project took hovering them one by one.
test("every project square has its name written with it", () => {
	const before = store.projects;
	store.projects = ["atlas-web", "api"].map((name) => ({ id: name, name, root: `/p/${name}`, kind: "git" }));
	const target = document.createElement("div");
	const app = flushSync(() => mount(SpaceDots, { target }));
	try {
		const shown = [...target.querySelectorAll("[role=tab]")].map((t) => t.textContent.trim());
		expect(shown).toEqual([expect.stringMatching(/ api$/), expect.stringMatching(/ atlas-web$/)]);
	} finally {
		unmount(app);
		store.projects = before;
	}
});

const { shell } = await import("./shell.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { docks } = await import("#lib/stores/docks.svelte.ts");
const { scrollsHorizontally } = await import("./scrollable.ts");

const DAY = 24 * 60 * 60 * 1000;
const project = (name: string, extra = {}) => ({
	id: name,
	name,
	root: `/p/${name}`,
	kind: "git",
	pinned: false,
	running: false,
	missing: null,
	...extra,
});

/** Mount the strip over `projects`; `idle` ones were last touched a month ago. */
function strip(projects, { idle = [], selected = null, width = 0, content = 0 } = {}) {
	const before = [store.projects, store.selected, ws.doc.worktrees];
	store.projects = projects;
	store.selected = selected;
	ws.doc.worktrees = idle.map((id) => ({ id, name: id, lastActivityAt: Date.now() - 30 * DAY }));
	// happy-dom lays nothing out: the scroller's size is given.
	const sizes = { clientWidth: width, scrollWidth: content };
	const real = Object.fromEntries(
		Object.keys(sizes).map((k) => [k, Object.getOwnPropertyDescriptor(HTMLElement.prototype, k)]),
	);
	for (const [k, v] of Object.entries(sizes))
		Object.defineProperty(HTMLElement.prototype, k, { configurable: true, get: () => v });
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SpaceDots, { target }));
	flushSync();
	const tabs = () => [...target.querySelectorAll<HTMLElement>("[role=tab]")];
	return {
		target,
		tabs,
		names: () => tabs().map((t) => t.getAttribute("aria-label")),
		done() {
			unmount(app);
			target.remove();
			for (const [k, d] of Object.entries(real))
				d ? Object.defineProperty(HTMLElement.prototype, k, d) : delete HTMLElement.prototype[k];
			[store.projects, store.selected, ws.doc.worktrees] = before;
			docks.spacesCollapsed = false;
		},
	};
}

// #1527: with 15 projects the strip took four rows; missing and long-unused ones do not take a place in it.
test("projects that are missing or not used lately take no place, the open one always does", () => {
	const t = strip(
		[
			project("active-but-old"),
			project("api"),
			project("gone", { missing: "root" }),
			project("old"),
			project("old-pinned", { pinned: true }),
			project("old-running", { running: true }),
		],
		{ idle: ["active-but-old", "old", "old-pinned", "old-running"], selected: "active-but-old" },
	);
	try {
		expect(t.names()).toEqual(["old-pinned", "active-but-old", "api", "old-running"]);
	} finally {
		t.done();
	}
});

test("the shortcut number goes to the project seen at that place", () => {
	const t = strip([project("a"), project("b"), project("c")], { idle: ["b"], selected: "a" });
	try {
		expect(t.names()).toEqual(["a", "c"]);
		shell.spaceAt(2);
		expect(store.selected).toBe("c");
	} finally {
		t.done();
	}
});

// The strip owns a sideways gesture that starts on it while it has something to scroll; else it switches projects.
test.each([
	["overflowing", 800, true],
	["fitting", 200, false],
])("a sideways swipe on an %s strip stays on the strip: %p", (_, content, owned) => {
	const t = strip([project("a"), project("b")], { selected: "a", width: 200, content });
	let outside = 0;
	t.target.addEventListener("wheel", () => outside++);
	try {
		const tab = t.tabs()[0]!;
		tab.dispatchEvent(new WheelEvent("wheel", { deltaX: 40, deltaY: 2, bubbles: true }));
		expect(outside).toBe(owned ? 0 : 1);
		expect(scrollsHorizontally(tab, t.target, 40)).toBe(owned);
	} finally {
		t.done();
	}
});

test("a mouse wheel scrolls an overflowing strip sideways", () => {
	const t = strip([project("a"), project("b")], { selected: "a", width: 200, content: 800 });
	try {
		const scroller = t.target.querySelector<HTMLElement>("[role=tablist]")!;
		scroller.scrollLeft = 0;
		const e = new WheelEvent("wheel", { deltaY: 60, bubbles: true, cancelable: true });
		t.tabs()[0]!.dispatchEvent(e);
		expect(scroller.scrollLeft).toBe(60);
		expect(e.defaultPrevented).toBe(true);
	} finally {
		t.done();
	}
});

test("arrows, Home and End move along the strip; only one tab is in the Tab order", () => {
	const t = strip([project("a"), project("b"), project("c")], { selected: "b" });
	const press = (key: string) =>
		flushSync(() =>
			document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })),
		);
	try {
		expect(t.tabs().map((x) => x.tabIndex)).toEqual([-1, 0, -1]);
		t.tabs()[1]!.focus();
		const at = () => document.activeElement!.getAttribute("aria-label");
		press("ArrowRight");
		expect(at()).toBe("c");
		press("ArrowRight");
		expect(at()).toBe("c");
		press("Home");
		expect(at()).toBe("a");
		press("End");
		expect(at()).toBe("c");
		press("ArrowLeft");
		expect(at()).toBe("b");
	} finally {
		t.done();
	}
});

test("one press collapses the strip, another opens it, and the choice is kept", async () => {
	const t = strip([project("a"), project("b")], { selected: "a" });
	try {
		const toggle = () => t.target.querySelector<HTMLButtonElement>("button[aria-expanded]")!;
		flushSync(() => toggle().click());
		expect(t.tabs()).toEqual([]);
		expect(toggle().getAttribute("aria-expanded")).toBe("false");
		expect(toggle().textContent).toContain("a");
		await Promise.resolve();
		expect(JSON.parse(localStorage.getItem("atlas.docks")!).spacesCollapsed).toBe(true);
		flushSync(() => toggle().click());
		expect(t.tabs().length).toBe(2);
	} finally {
		t.done();
	}
});
