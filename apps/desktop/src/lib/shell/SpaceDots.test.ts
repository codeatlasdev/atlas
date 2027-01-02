// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit(
	"Tooltip",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
);

const { projectsMock } = await import("../../../test/projectsMock.ts");
let added = 0;
let found = 0;
await (
	await import("../../../test/mockModule.ts")
).mockModule(
	"#lib/components/sidebar/projects.ts",
	() => projectsMock({ addProject: async () => void added++, showDiscover: async () => void found++ }),
	{
		real: false,
	},
);
const { until } = await import("../../../test/until.ts");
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
	// happy-dom lays nothing out: the scroller's size is given, and the last tab ends where the content does.
	const sizes = {
		clientWidth: () => width,
		// An icon that is held grows what scrolls, as in a browser.
		scrollWidth: (el) => content + (el.querySelector("[style*=translate]") ? 60 : 0),
		offsetWidth: () => 48,
		offsetLeft: (el) => (el.nextElementSibling ? 0 : content - 52),
	};
	const real = Object.fromEntries(
		Object.keys(sizes).map((k) => [k, Object.getOwnPropertyDescriptor(HTMLElement.prototype, k)]),
	);
	for (const [k, v] of Object.entries(sizes))
		Object.defineProperty(HTMLElement.prototype, k, {
			configurable: true,
			get() {
				return v(this);
			},
		});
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

// #1527: the soft edge fell between two icons and the line looked like it started there. A side with more has a mark.
test("every scroll position with more on a side has a mark on that side, and no other", () => {
	const t = strip([project("a"), project("b")], { selected: "a", width: 200, content: 800 });
	const mark = (side) => !!t.target.querySelector(`button[data-more="${side}"]`);
	try {
		const scroller = t.target.querySelector<HTMLElement>("[role=tablist]")!;
		for (const at of [0, 1, 2, 24, 52, 133, 300, 598, 599, 600]) {
			scroller.scrollLeft = at;
			flushSync(() => scroller.dispatchEvent(new Event("scroll")));
			expect({ at, left: mark("left"), right: mark("right") }).toEqual({ at, left: at > 1, right: at < 599 });
		}
	} finally {
		t.done();
	}
});

// Dropped anywhere, the last icon of a line that fits stayed faded behind an arrow that led nowhere.
test("an icon held past the end of a line that fits does not make it look cut", () => {
	const t = strip([project("a"), project("b"), project("c")], { selected: "a", width: 160, content: 160 });
	try {
		const scroller = t.target.querySelector<HTMLElement>("[role=tablist]")!;
		t.tabs()[2]!.style.transform = "translateX(60px)";
		flushSync(() => scroller.dispatchEvent(new Event("scroll")));
		expect(t.target.querySelector("button[data-more]")).toBeNull();
	} finally {
		t.done();
	}
});

test("pressing a mark moves one page that way", () => {
	const t = strip([project("a"), project("b")], { selected: "a", width: 200, content: 800 });
	const press = (side) => flushSync(() => t.target.querySelector(`button[data-more="${side}"]`).click());
	try {
		const scroller = t.target.querySelector<HTMLElement>("[role=tablist]")!;
		scroller.scrollLeft = 0;
		flushSync(() => scroller.dispatchEvent(new Event("scroll")));
		press("right");
		expect(scroller.scrollLeft).toBe(144);
		flushSync(() => scroller.dispatchEvent(new Event("scroll")));
		press("left");
		expect(scroller.scrollLeft).toBe(0);
	} finally {
		t.done();
	}
});

// The owner asked for a "+" tile in the line instead of a line of its own: it must stay one press away.
const addTile = (t) => t.target.querySelectorAll<HTMLButtonElement>('button[aria-label$="Add project…"]');

/** Press the tile and choose an entry of its menu (the menu lives on `<body>`). */
async function choose(tile: HTMLButtonElement, label: string) {
	flushSync(() => tile.click());
	await until(() => entry(label), `the ${label} entry`);
	flushSync(() => entry(label)!.click());
}
const entry = (label: string) =>
	[...document.querySelectorAll<HTMLElement>("[role=menuitem]")].find((e) => e.textContent.trim() === label);

test.each([0, 1, 2, 15, 40].flatMap((n) => [false, true].map((collapsed) => [n, collapsed])))(
	"with %i projects (collapsed: %p) the + tile is there, outside the scrolling line",
	(n, collapsed) => {
		docks.spacesCollapsed = collapsed;
		const t = strip(
			Array.from({ length: n }, (_, i) => project(`p${i}`)),
			{ selected: n ? "p0" : null, width: 200, content: n * 52 },
		);
		try {
			const [button, ...more] = addTile(t);
			expect(more).toEqual([]);
			expect(button.closest("[role=tablist]")).toBeNull();
		} finally {
			t.done();
		}
	},
);

// Find projects lost its magnifier in the footer: the + tile offers both ways in.
test("the + tile offers adding a folder and finding projects", async () => {
	const t = strip([project("a")], { selected: "a" });
	try {
		const before = [added, found];
		await choose(addTile(t)[0], "Add project…");
		expect([added, found]).toEqual([before[0] + 1, before[1]]);
		await choose(addTile(t)[0], "Find projects");
		expect([added, found]).toEqual([before[0] + 1, before[1] + 1]);
	} finally {
		t.done();
	}
});

// Owner: the open project's name was said twice, above the icons and under its tile.
test("the line above the tiles is only their heading; folded, it names the open project", () => {
	const t = strip([project("a-long-name"), project("b")], { selected: "a-long-name" });
	const head = () => t.target.querySelector("button[aria-expanded]").textContent.trim();
	try {
		expect(head()).toBe("Projects");
		expect(t.tabs()[0]!.title).toStartWith("a-long-name");
		flushSync(() => t.target.querySelector("button[aria-expanded]").click());
		expect(head()).toContain("a-long-name");
	} finally {
		t.done();
	}
});

const { api } = await import("#lib/api.ts");

test("⌥⇧ and an arrow moves the icon that has the focus, and the focus goes with it", async () => {
	const t = strip([project("a"), project("b"), project("c")], { selected: "a" });
	const kept = [];
	const real = api.arrange;
	api.arrange = async (...order) => void kept.push(order);
	try {
		t.tabs()[0]!.focus();
		const key = { key: "ArrowRight", altKey: true, shiftKey: true, bubbles: true, cancelable: true };
		document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", key));
		await until(() => t.names().join() === "b,a,c", "a after b");
		await until(() => document.activeElement === t.tabs()[1], "the focus on a");
		expect(kept).toEqual([[[], ["b", "a", "c"]]]);
	} finally {
		api.arrange = real;
		t.done();
	}
});

test("a right-click on an icon offers to pin and to move it where there is a place", async () => {
	const t = strip([project("a"), project("b")], { selected: "a" });
	try {
		const at = { clientX: 5, clientY: 5, bubbles: true, cancelable: true };
		t.tabs()[0]!.dispatchEvent(new MouseEvent("contextmenu", at));
		await until(() => entry("Move right"), "the menu");
		expect([!!entry("Pin to top"), !!entry("Move left")]).toEqual([true, false]);
	} finally {
		t.done();
	}
});

const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");

const server = (name: string, more = {}) => ({
	key: `ssh:atlas-crew@${name}`,
	name: `atlas-crew@${name}`,
	ok: true,
	conn: "ok",
	crewmates: [],
	...more,
});

/** The strip with `north` (one crewmate waits) and `south` (does not answer); the servers load after the mount. */
async function withServers(projects) {
	const before = crew.servers;
	const crewmates = [{ id: "c", name: "Nami", role: "", state: "needs_you" }];
	crew.servers = [server("north", { crewmates }), server("south", { ok: false, conn: "unreachable" })];
	const t = strip(projects, { selected: projects[0]?.id ?? null });
	// The tiles remembered from last time come first; these are the read ones.
	await until(() => (flushSync(), t.names().includes("south, Can't reach")), "the server tiles");
	const done = t.done;
	t.done = () => (
		done(),
		(crew.servers = before),
		(docks.stripServers = []),
		(ws.view = "worktree"),
		crewNav.dropPanel()
	);
	return t;
}

test("crew servers follow the projects, say their state and take no project number", async () => {
	const t = await withServers([project("a"), project("b")]);
	try {
		expect(t.names()).toEqual(["a", "b", "north, Online, 1 waits for you", "south, Can't reach"]);
		expect(shell.spaceIds).toEqual(["a", "b"]);
		t.tabs()[1]!.focus();
		document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
		expect(document.activeElement).toBe(t.tabs()[2]);
	} finally {
		t.done();
	}
});

test("pressing a server opens its page, and it is then the one marked as open", async () => {
	const t = await withServers([project("a")]);
	try {
		flushSync(() => t.tabs()[1]!.click());
		await until(() => (flushSync(), crewNav.panel), "the server's page");
		expect(crewNav.panel).toMatchObject({ kind: "settings", hostKey: "ssh:atlas-crew@north" });
		expect(t.tabs().map((x) => x.getAttribute("aria-selected"))).toEqual(["false", "true", "false"]);
	} finally {
		t.done();
	}
});

test("with a server and no project the strip still shows it", async () => {
	const t = await withServers([]);
	try {
		expect(t.tabs().map((x) => x.textContent.trim())).toEqual([
			expect.stringContaining("north"),
			expect.stringContaining("south"),
		]);
	} finally {
		t.done();
	}
});

// Owner's report (alpha.35): on a server's page he opened the Board and the strip marked a project as the open place.
test("the board and the organization of a server keep that server as the place, and a view of everything marks none", async () => {
	const { showView } = await import("#lib/crew/crewViews.ts");
	const t = await withServers([project("a")]);
	const marked = () => (flushSync(), t.tabs().map((x) => x.getAttribute("aria-selected")));
	try {
		for (const view of ["board", "organization"] as const) {
			crewNav.openSettings({ hostKey: "ssh:atlas-crew@north" });
			showView(view);
			expect(marked()).toEqual(["false", "true", "false"]);
		}
		ws.view = "agents";
		expect(marked()).toEqual(["false", "false", "false"]);
	} finally {
		t.done();
	}
});
