// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { join } from "node:path";
import fixture from "../../../../../../testdata/crew/crew_groups.json" with { type: "json" };

// #804 acceptance, on the real sidebar: with two crew servers it lists crewmates by group, each group naming its
// server, and a server with no groups looks as it always did. The crewmates and groups are what hostd's own
// serializer wrote (`crew_groups.json`); only the Tauri boundary is stubbed.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
// The theme store reads Vite-only `import.meta.glob`, which bun cannot load; the sidebar only needs it to exist.
await mockModule(
	join(import.meta.dir, "../../stores/theme.svelte.ts"),
	() => ({
		themes: { current: { appearance: "light" } },
	}),
	{ real: false },
);
// Dynamic imports on purpose: the module mocks above and the Svelte loader registered by test/setup.ts must exist
// before these modules load, which a static import cannot guarantee.
const uiKit = await import("../../../../test/uiKit.ts");
// The rows' menu is the real kit menu: these tests open it, as a person does.
await uiKit.useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuSub",
	"DropdownMenu/DropdownMenuSubTrigger",
	"DropdownMenu/DropdownMenuRadioGroup",
	"DropdownMenu/DropdownMenuRadioItem",
	"DropdownMenu/DropdownMenuLabel",
	"ContextMenu",
	"Button",
	"Tooltip",
);

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewSidebar } = await import("./CrewSidebar.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { parseGroups } = await import("#lib/crew/groups.ts");
const { crewView } = await import("#lib/crew/crewView.svelte.ts");
const { firstMate } = await import("./firstMate.svelte.ts");
const { crewNav } = await import("./navigate.svelte.ts");

const groups = parseGroups(fixture.group_list);
const mate = (c, name) => ({
	...c,
	name,
	state: "idle",
	queued: 0,
	approval: "ask",
	triggers: [],
	routines: [],
});
const inAlpha = (name, id) => mate({ ...fixture.crewmate_in_group, id }, name);
const loose = (name, id) => mate({ ...fixture.crewmate_in_default_group, id }, name);

// The rows' enter and crossfade transitions run `Element.animate`, which happy-dom lacks.
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});
let done;
beforeEach(() => {
	localStorage.clear();
	firstMate.reload();
	crewNav.closePanel();
	crewView.value = "chat";
});
afterEach(() => {
	done?.();
	done = undefined;
});

async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(CrewSidebar, { target, props: { onintegrations() {}, onsettings() {}, onhelp() {} } }),
	);
	done = () => (unmount(app), target.remove());
	await tick();
	return target;
}

const texts = (target, selector) => [...target.querySelectorAll(selector)].map((e) => e.textContent.trim());

test("two crew servers: the groups come first, each naming its server, and the rest stay under their server", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{
			key: "ssh:one",
			name: "box one",
			ok: true,
			groups,
			crewmates: [inAlpha("Aria", "a1"), inAlpha("Bo", "b1"), loose("Cy", "c1")],
		},
		{
			key: "ssh:two",
			name: "box two",
			ok: true,
			groups: groups.slice(0, 1),
			crewmates: [inAlpha("Dee", "d2"), loose("Eli", "e2")],
		},
	];
	const target = await render();

	expect(texts(target, ".group-name")).toEqual(["Alpha", "Beta", "Alpha"]);
	expect(texts(target, ".group-server")).toEqual(["box one", "box one", "box two"]);
	// Beta has nobody: it says so rather than vanish.
	expect(texts(target, ".group-empty")).toHaveLength(1);
	// The server headers that remain are for the crewmates of no group.
	expect(texts(target, ".host-hd:not(.group-hd)")).toEqual(["box one", "box two"]);
	const text = target.textContent;
	for (const name of ["Aria", "Bo", "Cy", "Dee", "Eli"]) expect(text).toContain(name);
	// Aria is the hero (first crewmate), then the list: Bo under Alpha of box one, Cy under box one's own section.
	const order = text.indexOf("Bo") < text.indexOf("Cy") && text.indexOf("Dee") < text.indexOf("Cy");
	expect(order).toBe(true);
});

test("a server with no groups looks as it does today: no group header, the host header only with several servers", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{ key: "ssh:one", name: "box one", ok: true, crewmates: [loose("Cy", "c1"), loose("Di", "d1")] },
	];
	const target = await render();
	expect(texts(target, ".group-name")).toEqual([]);
	expect(texts(target, ".host-hd")).toEqual([]);
	expect(target.textContent).toContain("Cy");

	crew.servers = [
		...crew.servers,
		{ key: "ssh:two", name: "box two", ok: true, crewmates: [loose("Eli", "e2")] },
	];
	await tick();
	flushSync();
	expect(texts(target, ".group-hd")).toEqual([]);
	expect(texts(target, ".host-hd")).toEqual(["box one", "box two"]);
});

test("a paused group says so in its header and offers Resume; an active one offers Pause; no capability, no button", async () => {
	const paused = parseGroups({ groups: [fixture.group_pause] });
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{
			key: "ssh:one",
			name: "box one",
			ok: true,
			groupStatusCap: true,
			groups: [...paused, { ...groups[1], status: "active" }],
			crewmates: [inAlpha("Aria", "a1"), inAlpha("Bo", "b1")],
		},
		{
			key: "ssh:old",
			name: "old box",
			ok: true,
			groups: paused,
			crewmates: [inAlpha("Dee", "d2")],
		},
	];
	const target = await render();
	// The two paused groups wear the tag (Alpha of each box), the active Beta does not.
	expect(texts(target, ".group-hd .status-tag")).toEqual(["Paused", "Paused"]);
	expect(target.querySelectorAll(".group-hd")[0].dataset.status).toBe("paused");
	// The actions of a group live in its "…" menu (never four icons on every header). box one: Alpha (paused) resumes, Beta
	// (active) pauses; the old box has no pause capability, so its group has no menu at all.
	const mores = [...target.querySelectorAll(".group-more")];
	expect(mores.map((b) => b.getAttribute("aria-label"))).toEqual([
		`More actions for group ${paused[0].name}`,
		`More actions for group ${groups[1].name}`,
	]);
	const itemsOf = async (button) => {
		button.click();
		await settle();
		const labels = [...document.querySelectorAll("[role=menuitem]")].map((e) => e.textContent.trim());
		button.click();
		await settle();
		return labels;
	};
	expect(await itemsOf(mores[0])).toEqual([`Resume group ${paused[0].name}`]);
	expect(await itemsOf(mores[1])).toEqual([`Pause group ${groups[1].name}`]);
	// There is no pencil that opens a raw URL prompt: the repositories are a field of the group's settings.
	expect(target.querySelector(".group-edit")).toBeNull();
});

const settle = async () => (flushSync(), await tick(), await new Promise((r) => setTimeout(r, 30)));
const rowOf = (target, name) =>
	[...target.querySelectorAll(".row-wrap")].find(
		(r) => r.querySelector(".name")?.textContent.trim() === name,
	);
const menuItems = () => [...document.querySelectorAll("[role=menuitem]")].map((e) => e.textContent.trim());
const withStatus = { statusCap: true };

// F3: the grouped list was a copy of the ungrouped one without `status` and `statusActions`, so a paused crewmate in a
// group wore no tag and its menu offered only Profile and Delete.
test("a paused crewmate inside a group wears the Paused chip and its menu offers Resume and Archive", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{
			key: "ssh:one",
			name: "box one",
			ok: true,
			...withStatus,
			groups,
			crewmates: [inAlpha("Aria", "a1"), { ...inAlpha("Bo", "b1"), status: "paused" }],
		},
	];
	const target = await render();
	const bo = rowOf(target, "Bo");
	expect(texts(target, ".group-name")).toContain("Alpha");
	expect(bo.querySelector(".presence-chip").textContent.trim()).toBe("Paused");
	bo.querySelector(".crewmate-more").click();
	await settle();
	expect(menuItems()).toEqual([
		"Message",
		"View profile",
		"Rename",
		"Customize look",
		"Mode",
		"Move to group…",
		"Make first mate",
		"Resume",
		"Archive",
		"Delete",
	]);
});

// F4: the first mate had no menu and could never be un-starred.
test("the first mate has the same menu; Remove first mate takes the hero away until one is chosen", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{
			key: "ssh:one",
			name: "box one",
			ok: true,
			...withStatus,
			crewmates: [loose("Cy", "c1"), loose("Di", "d1")],
		},
	];
	const target = await render();
	expect(target.querySelector(".hero-name").textContent.trim()).toBe("Cy");
	target.querySelector(".hero-more .crewmate-more").click();
	await settle();
	expect(menuItems()).toContain("Remove first mate");
	expect(menuItems()).toContain("Pause");
	[...document.querySelectorAll("[role=menuitem]")]
		.find((e) => e.textContent.trim() === "Remove first mate")
		.click();
	await settle();
	expect(target.querySelector(".hero-name")).toBeNull();
	// Both crewmates are in the list now, and a row's menu can make one the first mate again.
	expect(rowOf(target, "Cy")).toBeDefined();
	rowOf(target, "Di").querySelector(".crewmate-more").click();
	await settle();
	[...document.querySelectorAll("[role=menuitem]")]
		.find((e) => e.textContent.trim() === "Make first mate")
		.click();
	await settle();
	expect(target.querySelector(".hero-name").textContent.trim()).toBe("Di");
});

// F1: a click on a crewmate changed the selection and showed nothing unless the view already was the chat.
test("choosing a crewmate, in the list or as first mate, shows its chat from any view and closes a panel", async () => {
	const selected = [];
	const real = crew.select.bind(crew);
	crew.select = async (h, id) => void selected.push([h, id]);
	try {
		crew.servers = [
			{ key: "", name: "This computer", crewmates: [], ok: true },
			{ key: "ssh:one", name: "box one", ok: true, crewmates: [loose("Cy", "c1"), loose("Di", "d1")] },
		];
		const target = await render();
		for (const view of ["organization", "attention", "board"]) {
			crewView.value = view;
			crewNav.openProfile("ssh:one", "c1");
			rowOf(target, "Di").querySelector(".row").click();
			await settle();
			expect(crewView.value).toBe("chat");
			expect(crewNav.panel).toBeNull();
		}
		crewView.value = "board";
		target.querySelector(".hero-btn").click();
		await settle();
		expect(crewView.value).toBe("chat");
		expect(selected).toEqual([
			["ssh:one", "d1"],
			["ssh:one", "d1"],
			["ssh:one", "d1"],
			["ssh:one", "c1"],
		]);
	} finally {
		crew.select = real;
	}
});

// The maintainer's top complaint: a server that was only connecting said "Can't reach" and waited for a click on Try again.
test("a crew server that is loading or connecting says it is connecting, never can't reach, and offers no Retry", async () => {
	const server = { key: "ssh:atlas-crew@one", name: "atlas-crew@box-one", ok: false, crewmates: [] };
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{ ...server, ok: true, conn: "loading" },
	];
	const target = await render();
	expect(target.textContent).toContain("Connecting to box-one…");
	expect(target.textContent).not.toContain("Can't reach");
	expect(target.querySelector(".invite")).toBeNull();
	expect([...target.querySelectorAll("button")].some((b) => b.textContent.trim() === "Retry")).toBe(false);

	// Its tunnel is coming up (hostd says so): the same words, with the raw `ssh:` key and "try again" nowhere.
	crew.servers[1] = {
		...server,
		conn: "connecting",
		error: "ssh:atlas-crew@one is still connecting; try again in a few seconds",
		retryAt: Date.now() + 4000,
	};
	await settle();
	expect(target.textContent).toContain("Connecting to box-one…");
	expect(target.textContent).not.toContain("ssh:");
	expect(target.textContent).not.toContain("Can't reach");

	// It answered: the row goes and the crew shows.
	crew.servers[1] = { ...server, ok: true, conn: "ok", error: undefined, crewmates: [loose("Cy", "c1")] };
	await settle();
	expect(target.textContent).not.toContain("Connecting to");
	expect(target.textContent).toContain("Cy");
});

test("an unreachable crew server names itself and the reason, counts down to its next try and has a Retry that shows it is working", async () => {
	const retries = [];
	const real = crew.retryServer.bind(crew);
	crew.retryServer = async (key) => void retries.push(key);
	try {
		crew.servers = [
			{ key: "", name: "This computer", crewmates: [], ok: true },
			{
				key: "ssh:atlas-crew@one",
				name: "atlas-crew@box-one",
				ok: false,
				conn: "unreachable",
				error: "Permission denied (publickey)",
				retryAt: Date.now() + 4000,
				crewmates: [],
			},
		];
		const target = await render();
		expect(target.textContent).toContain("Can't reach box-one");
		// The tool's words are there for whoever debugs it, folded under Details, not the headline.
		const detail = target.querySelector("details");
		expect(detail.open).toBe(false);
		expect(detail.textContent).toContain("Permission denied (publickey)");
		expect(target.textContent).toMatch(/Retrying in [1-4]s/);
		const retry = [...target.querySelectorAll("button")].find((b) => b.textContent.trim() === "Retry");
		retry.click();
		expect(retries).toEqual(["ssh:atlas-crew@one"]);
		// A read in flight: the button is busy and the countdown gives way to it.
		crew.servers[1] = { ...crew.servers[1], retrying: true };
		await settle();
		expect(target.textContent).not.toContain("Retrying in");
		expect(retry.getAttribute("aria-busy")).toBe("true");
	} finally {
		crew.retryServer = real;
	}
});

// Archived crewmates took ⌘n slots and could become the hero.
test("archived crewmates are out of the list, the first mate and ⌘1…⌘9, and wait in a collapsed Archived section", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{
			key: "ssh:one",
			name: "box one",
			ok: true,
			statusCap: true,
			crewmates: [{ ...loose("Old", "o1"), status: "archived" }, loose("Cy", "c1"), loose("Di", "d1")],
		},
	];
	const target = await render();
	// The first crewmate in server order is archived: the hero is the first one that is not.
	expect(target.querySelector(".hero-btn").getAttribute("aria-label")).toContain("Cy");
	expect(crew.sidebarOrder.map((e) => e.crewmateId)).toEqual(["c1", "d1"]);
	expect(rowOf(target, "Old")).toBeUndefined();
	const head = target.querySelector(".archived-hd button");
	expect(head.textContent).toContain("Archived (1)");
	head.click();
	await settle();
	expect(rowOf(target, "Old")).toBeDefined();
	expect(crew.sidebarOrder.map((e) => e.crewmateId)).toEqual(["c1", "d1"]);
});

// Seen on a real crew server: with the first mate alone the list under it was an empty column.
test("a crew of one invites a second crewmate under the first mate; it opens recruiting and goes once there are two", async () => {
	const { recruit } = await import("./actions.svelte.ts");
	const seeds = [];
	const start = recruit.start;
	recruit.start = (seed = {}) => void seeds.push(seed);
	try {
		crew.servers = [
			{ key: "", name: "This computer", crewmates: [], ok: true },
			{ key: "ssh:atlas-crew@one", name: "box one", ok: true, crewmates: [loose("Cy", "c1")] },
		];
		const target = await render();
		const invite = target.querySelector(".invite");
		expect(invite?.textContent).toContain("Recruit a crewmate");
		invite.click();
		expect(seeds).toEqual([{}]);
		crew.servers[1] = { ...crew.servers[1], crewmates: [loose("Cy", "c1"), loose("Di", "d1")] };
		await settle();
		expect(target.querySelector(".invite")).toBeNull();
	} finally {
		recruit.start = start;
	}
});

test("a crew server that is not reachable invites nobody: the can't-reach row says what is wrong", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{
			key: "ssh:atlas-crew@one",
			name: "box one",
			ok: false,
			error: "refused",
			crewmates: [loose("Cy", "c1")],
		},
	];
	const target = await render();
	expect(target.querySelector(".invite")).toBeNull();
});

test("two crew servers may hold a crewmate with the same id: both rows show", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{ key: "ssh:one", name: "box one", ok: true, crewmates: [loose("Cy", "same"), loose("Di", "d1")] },
		{ key: "ssh:two", name: "box two", ok: true, crewmates: [loose("Eli", "same")] },
	];
	const target = await render();
	expect(texts(target, ".name")).toContain("Eli");
	expect(texts(target, ".name")).toContain("Di");
});

// SN9, SN10, SN18: the footer had a user button that did nothing, a hand-made menu that showed one server, and an
// "Add a crew server" that began with two intro screens.
test("the footer has no dead user button; its menu lists every crew server with its own status and a Retry for the one that is down", async () => {
	const retries = [];
	const real = crew.retryServer.bind(crew);
	crew.retryServer = async (key) => void retries.push(key);
	try {
		crew.servers = [
			{ key: "", name: "This computer", crewmates: [], ok: true },
			{
				key: "ssh:atlas-crew@one",
				name: "atlas-crew@one",
				ok: true,
				conn: "ok",
				crewmates: [loose("Cy", "c1")],
			},
			{
				key: "ssh:atlas-crew@two",
				name: "atlas-crew@two",
				ok: false,
				conn: "unreachable",
				error: "timeout",
				crewmates: [],
			},
		];
		const target = await render();
		expect(target.querySelector(".footer-user-btn")).toBeNull();
		const pill = target.querySelector(".footer-pill");
		pill.click();
		await settle();
		const items = menuItems();
		expect(items).toContain("one Online");
		expect(items).toContain("two Can't reach");
		expect(items).toContain("Add a crew server");
		// One New group (it asks which server when several answer): it is there because one answers.
		expect(items.filter((t) => t.startsWith("New group"))).toEqual(["New group…"]);
		const retry = [...document.querySelectorAll("[role=menuitem]")].find(
			(e) => e.textContent.trim() === "Retry",
		);
		retry.click();
		await settle();
		expect(retries).toEqual(["ssh:atlas-crew@two"]);
	} finally {
		crew.retryServer = real;
	}
});

test("with no crew server the footer button starts the setup at the connect step, not at the intro", async () => {
	const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
	const steps = [];
	const real = crewOnboarding.openAt;
	crewOnboarding.openAt = (step) => void steps.push(step);
	try {
		crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
		// Over the empty chat the panel has this button itself: not twice on one screen.
		expect((await render()).querySelector(".footer-pill--launch")).toBeNull();
		done();
		crewView.value = "board";
		const target = await render();
		target.querySelector(".footer-pill--launch").click();
		expect(steps).toEqual(["connect"]);
	} finally {
		crewOnboarding.openAt = real;
	}
});

// Seen on a fresh install: the empty panel said "recruit your first one" and its Recruit button opened the tour, because
// a crewmate needs a crew server and there was none. With no server it says so and its one button adds one.
test("with no crew server the empty panel asks for a server and its button opens the connect step", async () => {
	const { default: WorkspaceEmpty } = await import("./WorkspaceEmpty.svelte");
	const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
	const steps = [];
	const real = crewOnboarding.openAt;
	crewOnboarding.openAt = (step) => void steps.push(step);
	const target = document.createElement("div");
	document.body.append(target);
	let app;
	try {
		crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
		app = flushSync(() => mount(WorkspaceEmpty, { target }));
		expect(target.textContent).toContain("A crew runs on a server of yours");
		expect(target.textContent).not.toContain("recruit your first one");
		const buttons = [...target.querySelectorAll("button")];
		expect(buttons.map((b) => b.textContent.trim())).toEqual(["Add a crew server"]);
		buttons[0].click();
		expect(steps).toEqual(["connect"]);
	} finally {
		crewOnboarding.openAt = real;
		if (app) unmount(app);
		target.remove();
	}
});

test("the + tile stays on the tab order while recruiting and says why it does nothing", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{
			key: "ssh:atlas-crew@one",
			name: "atlas-crew@one",
			ok: true,
			conn: "ok",
			crewmates: [loose("Cy", "c1")],
		},
	];
	crewNav.openRecruit({ hostKey: "ssh:atlas-crew@one" });
	const target = await render();
	const plus = target.querySelector("[data-side='add']");
	expect(plus.disabled).toBe(false);
	expect(plus.getAttribute("aria-disabled")).toBe("true");
	expect(plus.getAttribute("aria-label")).toBe("A crewmate is already being recruited");
});

// Archiving a crewmate: the rows below slid up over 200 ms while the "Archived (1)" header was already at its place,
// drawn over the last row (in a window that draws no frames it stayed there). Both must move together.
test("a row that leaves moves the rest at once, like the Archived header; a reorder still glides", async () => {
	const slides = [];
	const animate = Element.prototype.animate;
	const rect = Element.prototype.getBoundingClientRect;
	// The animations finish at once: Svelte starts the real slide when its zero-length lead-in ends.
	Element.prototype.animate = function (frames, options) {
		// `animate:flip` moves in two axes; the rows' enter and leave use `translateY`.
		if (JSON.stringify(frames).includes("translate(")) slides.push(options.duration);
		return Object.defineProperty(animate.call(this, frames, options), "onfinish", {
			set: (done) => queueMicrotask(done),
		});
	};
	Element.prototype.getBoundingClientRect = function () {
		return new DOMRect(0, [...(this.parentElement?.children ?? [])].indexOf(this) * 40, 200, 40);
	};
	try {
		const mates = ["a", "b", "c", "d"].map((n) => loose(n, n));
		crew.servers = [{ key: "ssh:x", name: "x", ok: true, conn: "ok", statusCap: true, crewmates: mates }];
		await render();
		const settle = async () => {
			flushSync();
			await new Promise((r) => setTimeout(r, 0));
		};
		slides.length = 0;
		crew.servers[0].crewmates = [mates[0], mates[1], { ...mates[2], status: "archived" }, mates[3]];
		await settle();
		expect(slides.filter((d) => d > 0)).toEqual([]);
		// The same rows in another order ("a" stays the first mate at the top).
		crew.servers[0].crewmates = [mates[0], mates[3], { ...mates[2], status: "archived" }, mates[1]];
		// On a busy machine the lead-in ends some turns of the loop later.
		for (let i = 0; i < 100 && !slides.some((d) => d > 0); i++) await settle();
		expect(slides.some((d) => d > 0)).toBe(true);
	} finally {
		Element.prototype.animate = animate;
		Element.prototype.getBoundingClientRect = rect;
		crew.servers = [];
	}
});

// Seen in the gallery (audit 1.5.0-alpha.32): a server with nobody left the column with "All quiet" and no way to
// recruit.
test("a server with nobody on it invites the first crewmate and does not call an empty crew quiet", async () => {
	crew.servers = [{ key: "ssh:atlas-crew@box", name: "box", ok: true, conn: "ok", crewmates: [] }];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(CrewSidebar, { target, props: { onintegrations() {}, onsettings() {}, onhelp() {} } }),
	);
	expect(target.textContent).toContain("Recruit a crewmate");
	expect(target.querySelector("[data-side='add']")).not.toBeNull();
	unmount(app);
	target.remove();
});

const place = (target, name) =>
	[...target.querySelectorAll("[data-side='place']")].find((b) => b.textContent.includes(name));

test("Needs you counts what waits for the person, a blocked pull request aside, and opens the list", async () => {
	crew.servers = [
		{ key: "ssh:x", name: "x", ok: true, conn: "ok", runCap: true, crewmates: [loose("Ana", "a")] },
		// An older server keeps no list: its waiting crewmate still counts.
		{
			key: "ssh:old",
			name: "old",
			ok: true,
			conn: "ok",
			crewmates: [{ ...loose("Bo", "b"), state: "needs_you" }],
		},
	];
	const entry = (id, ready) => ({ id, kind: "merge_ready", crewmateId: "a", since: 1, ready });
	crew.attention = { "ssh:x": { entries: [entry("one", 1), entry("two", 0)], readAt: 0 } };
	try {
		const target = await render();
		const needs = place(target, "Needs you");
		expect(needs.querySelector("[data-waiting]").textContent).toBe("2");
		needs.click();
		flushSync();
		expect(crewView.value).toBe("attention");
		// One thing is on at a time.
		expect([...target.querySelectorAll("[data-on]")].map((e) => e.textContent.trim())).toEqual([
			"Needs you 2",
		]);
	} finally {
		crew.attention = {};
	}
});

test("the filter keeps the crewmates it names and says when nobody matches", async () => {
	crew.servers = [
		{ key: "ssh:x", name: "x", ok: true, conn: "ok", crewmates: [loose("Aria", "a"), loose("Boris", "b")] },
	];
	const target = await render();
	const field = target.querySelector("[data-side='search'] input");
	const type = (value) => {
		field.value = value;
		field.dispatchEvent(new Event("input", { bubbles: true }));
		flushSync();
	};
	type("bor");
	expect(target.textContent).toContain("Boris");
	expect(target.textContent).not.toContain("Aria");
	type("zzz");
	expect(target.textContent).toContain('No crewmate matches "zzz"');
	// It is still there after a visit to the other workspace (the sidebar mounts again).
	done();
	const again = await render();
	expect(again.querySelector("[data-side='search'] input").value).toBe("zzz");
	const back = again.querySelector("[data-side='search'] input");
	back.value = "";
	back.dispatchEvent(new Event("input", { bubbles: true }));
});
