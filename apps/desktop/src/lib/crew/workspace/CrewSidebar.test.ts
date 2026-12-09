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
await uiKit.installUiKit();

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewSidebar } = await import("./CrewSidebar.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { parseGroups } = await import("#lib/crew/groups.ts");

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

let done;
beforeEach(() => localStorage.clear());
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
