// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { join } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

// One sidebar: a crewmate of the open project's repository is listed under the project, once; the others at the end.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd !== "project_git_info") return new Promise(() => {});
		return { url: args.path === "/p/shop" ? "https://github.com/acme/shop.git" : null };
	},
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
await mockModule("@tauri-apps/api/webview", () => ({
	getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
await mockModule(
	join(import.meta.dir, "../stores/theme.svelte.ts"),
	() => ({ themes: { current: { appearance: "light" } } }),
	{ real: false },
);
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Spinner", "Button", "Button/IconButton", "Tooltip", "DropdownMenu", "ContextMenu", "Checkbox");

const { flushSync, mount, unmount } = await import("svelte");
const { default: Sidebar } = await import("#lib/components/Sidebar.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { shell } = await import("#lib/shell/shell.svelte.ts");
const { stopNativeSwipe } = await import("#lib/shell/nativeSwipe.ts");
const { forgetSharedPeople } = await import("#lib/crew/people/people.svelte.ts");

const saved = [store.projects, store.loaded, store.selected, crew.servers];
let done;
afterAll(() => {
	done?.();
	stopNativeSwipe();
	// Nothing answers here, so the people it asked for are being read for ever: the next file would wait for them.
	forgetSharedPeople();
	[store.projects, store.loaded, store.selected, crew.servers] = saved;
});

const until = async (what, ok) => {
	for (let i = 0; i < 200; i++) {
		flushSync();
		if (ok()) return;
		await new Promise((r) => setTimeout(r, 10));
	}
	throw new Error(`never: ${what}`);
};

test("the project's crewmates are under it, the rest once at the end, and there is no switch", async () => {
	const mate = (id, name, url) => ({
		id,
		name,
		role: "",
		agent: "omp",
		approval: "ask",
		state: "idle",
		status: "active",
		queued: 0,
		project: { kind: "git", url },
	});
	store.projects = [{ id: "shop", name: "shop", kind: "project", root: "/p/shop", parent: null }];
	store.loaded = true;
	store.selected = "shop";
	crew.servers = [
		{
			key: "ssh:box",
			name: "box",
			ok: true,
			conn: "ok",
			crewmates: [
				mate("z", "Zoro", "git@github.com:acme/shop.git"),
				mate("r", "Robin", "git@github.com:acme/blog.git"),
			],
		},
	];
	expect(shell.activeId).toBe("shop");
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Sidebar, { target }));
	done = () => (unmount(app), target.remove());
	const names = (root) => [...root.querySelectorAll(".row-wrap .name")].map((e) => e.textContent.trim());
	await until("the project's crewmate", () => names(target).includes("Zoro"));
	await until("the other crewmates' section", () => target.textContent.includes("Other crewmates"));
	expect(names(target)).toEqual(["Zoro"]);
	[...target.querySelectorAll("button")].find((b) => b.textContent.includes("Other crewmates")).click();
	await until("the others open", () => names(target).includes("Robin"));
	expect(names(target).filter((n) => n === "Zoro")).toHaveLength(1);
	expect(target.querySelector("[data-side='switch']")).toBeNull();
});

test("the filter finds a crewmate of a project that is not open", async () => {
	const { default: SidebarCrew } = await import("./SidebarCrew.svelte");
	const mate = (id, name, url) => ({
		id,
		name,
		role: "",
		agent: "omp",
		approval: "ask",
		state: "idle",
		status: "active",
		queued: 0,
		project: { kind: "git", url },
	});
	const blog = "git@github.com:acme/blog.git";
	store.projects = [
		{ id: "shop", name: "shop", kind: "project", root: "/p/shop", parent: null },
		{ id: "blog", name: "blog", kind: "project", root: "/p/blog", parent: null, last_remote: blog },
	];
	store.loaded = true;
	store.selected = "shop";
	crew.servers = [
		{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [mate("r", "Robin", blog)] },
	];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SidebarCrew, { target, props: { filter: "rob" } }));
	await until("Robin", () => target.textContent.includes("Robin"));
	unmount(app);
	target.remove();
});

// The person's own terminals sit under this list: they must not move when the crew is read.
test("the room of the project's crew is kept until it is read, then it is the list's own", async () => {
	const { default: ProjectPeople } = await import("./ProjectPeople.svelte");
	localStorage.setItem("atlas.place.peopleRoom.shop", "120");
	const project = { id: "shop", name: "shop", kind: "project", root: "/p/shop", parent: null };
	store.projects = [project];
	crew.servers = [{ key: "ssh:box", name: "box", ok: true, conn: "loading", crewmates: [] }];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(ProjectPeople, { target, props: { project } }));
	const roster = target.querySelector(".roster");
	expect(roster.style.minHeight).toBe("120px");
	crew.servers = [{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [] }];
	flushSync();
	expect(roster.style.minHeight).toBe("");
	unmount(app);
	target.remove();
	localStorage.removeItem("atlas.place.peopleRoom.shop");
});

// "Board" came in with the crew on every start and pushed the whole list down.
test("whether there is a crewmate is known from the last time, until the crew is read", async () => {
	const { crewWaiting } = await import("#lib/stores/crewWaiting.svelte.ts");
	const mate = { id: "c1", name: "Robin", role: "Tests", status: "idle" };
	crew.servers = [{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [mate] }];
	flushSync();
	expect([crewWaiting.any, localStorage.getItem("atlas.crew.had")]).toEqual([true, "1"]);
	crew.servers = [{ key: "ssh:box", name: "box", ok: true, conn: "loading", crewmates: [] }];
	flushSync();
	expect(crewWaiting.any).toBe(true);
	crew.servers = [{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [] }];
	flushSync();
	expect(crewWaiting.any).toBe(false);
});
