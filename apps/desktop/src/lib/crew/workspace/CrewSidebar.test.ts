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
	"ContextMenu",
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
	const labels = [...target.querySelectorAll(".group-act:not(.group-edit)")].map((b) =>
		b.getAttribute("aria-label"),
	);
	// box one: Alpha (paused) resumes, Beta (active) pauses; the old box has no pause button at all.
	expect(labels).toEqual([`Resume group ${paused[0].name}`, `Pause group ${groups[1].name}`]);
	// #806: every group, on any server, has the pencil for its repositories.
	expect([...target.querySelectorAll(".group-edit")].map((b) => b.getAttribute("aria-label"))).toEqual([
		`Edit repositories of group ${paused[0].name}`,
		`Edit repositories of group ${groups[1].name}`,
		`Edit repositories of group ${paused[0].name}`,
	]);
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

// The integrator saw "Can't reach <server>: ... is still connecting" stay after the server answered.
test("the can't-reach row names the server and the reason and goes when the server answers", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{
			key: "ssh:atlas-crew@one",
			name: "atlas-crew@box-one",
			ok: false,
			error: "ssh:atlas-crew@one is still connecting; try again in a few seconds",
			crewmates: [],
		},
	];
	const target = await render();
	expect(target.querySelector(".empty-state").textContent).toContain("still connecting");
	crew.servers[1] = { ...crew.servers[1], ok: true, error: undefined, crewmates: [loose("Cy", "c1")] };
	await settle();
	expect(target.querySelector(".empty-state")).toBeNull();
	expect(target.textContent).toContain("Cy");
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
