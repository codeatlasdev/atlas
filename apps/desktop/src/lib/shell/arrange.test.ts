// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

// The person puts their projects in an order of their own (his words: "fixar projetos, mudar a ordem deles").
const kept = [];
let refuse = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd !== "projects_arrange") return cmd === "projects_list" ? listed : null;
		if (refuse) throw "disk full";
		kept.push(args);
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await mockModule("#lib/stores/theme.svelte.ts", () => ({ themes: { xterm: {} } }), { real: false });
const { toast } = await import("@codeatlasdev/ui");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { arranged, dragTab, moveProject } = await import("./arrange.ts");

const project = (id, extra = {}) => ({
	id,
	name: id,
	root: `/p/${id}`,
	pinned: false,
	parent: null,
	...extra,
});
let listed = [];
const names = () => store.sorted.map((p) => (p.pinned ? `${p.id}*` : p.id));
afterEach(() => {
	kept.length = 0;
	refuse = false;
	store.projects = [];
	document.body.innerHTML = "";
});

test("a place among the pinned ones pins it, a place past them unpins it, and the border keeps what it was", () => {
	const list = [
		{ id: "a", pinned: true },
		{ id: "b", pinned: true },
		{ id: "c", pinned: false },
		{ id: "d", pinned: false },
	];
	expect(arranged(list, "d", 1)).toEqual({ pinned: ["a", "d", "b"], others: ["c"] });
	expect(arranged(list, "d", 2)).toEqual({ pinned: ["a", "b"], others: ["d", "c"] });
	expect(arranged(list, "a", 1)).toEqual({ pinned: ["b", "a"], others: ["c", "d"] });
	expect(arranged(list, "a", 2)).toEqual({ pinned: ["b"], others: ["c", "a", "d"] });
});

test("the order is on screen at once, is kept, and holds the projects the strip does not show", async () => {
	store.projects = ["d", "c", "b", "a", "old"].map((id) => project(id));
	expect(names()).toEqual(["a", "b", "c", "d", "old"]);
	const shown = store.sorted.filter((p) => p.id !== "old");
	const done = moveProject(shown, "d", 0);
	expect(names()).toEqual(["d", "a", "b", "c", "old"]);
	await done;
	expect(kept).toEqual([{ pinned: [], others: ["d", "a", "b", "c", "old"] }]);
	// One added later has no place yet: it comes after, and nothing the person ordered moves.
	store.projects = [...store.projects, project("aa")];
	expect(names()).toEqual(["d", "a", "b", "c", "old", "aa"]);
});

test("an order that could not be kept goes back to the one that is", async () => {
	listed = ["a", "b"].map((id) => project(id));
	store.projects = listed;
	refuse = true;
	const said = [];
	const real = toast.error;
	toast.error = (text) => said.push(text);
	try {
		await moveProject(store.sorted, "b", 0);
		await Bun.sleep(0);
	} finally {
		toast.error = real;
	}
	expect([names(), said]).toEqual([["a", "b"], ["disk full"]]);
});

/** A strip of 48 px tabs, 4 px apart: happy-dom lays nothing out. */
function line(n) {
	const el = document.createElement("div");
	el.style.columnGap = "4px";
	el.getBoundingClientRect = () => ({ left: 0, right: 1000 });
	el.scrollBy = () => {};
	for (let i = 0; i < n; i++) {
		const tab = document.createElement("button");
		tab.setAttribute("role", "tab");
		Object.defineProperty(tab, "offsetLeft", { value: 100 + i * 52 });
		Object.defineProperty(tab, "offsetWidth", { value: 48 });
		el.append(tab);
	}
	document.body.append(el);
	return el;
}
const pointer = (type, clientX) => {
	const e = new Event(type, { bubbles: true, cancelable: true });
	return Object.assign(e, { pointerId: 1, clientX, button: 0 });
};

test("a drag makes room, drops where it was left, and its release opens nothing", () => {
	const el = line(4);
	const [tab, second, third] = el.children;
	const dropped = [];
	let opened = 0;
	tab.addEventListener("click", () => opened++);
	dragTab(pointer("pointerdown", 124), tab, el, (to) => dropped.push(to));
	dispatchEvent(pointer("pointermove", 124 + 2 * 52 + 10));
	expect([second.style.transform, third.style.transform]).toEqual(["translateX(-52px)", "translateX(-52px)"]);
	expect(tab.dataset.held).toBe("");
	dispatchEvent(pointer("pointerup", 238));
	tab.dispatchEvent(new Event("click", { bubbles: true, cancelable: true }));
	expect([dropped, opened, second.style.transform, tab.dataset.held]).toEqual([[2], 0, "", undefined]);
});

test("a press that barely moves is a click, and Escape puts a dragged one back", () => {
	const el = line(3);
	const tab = el.children[1];
	const dropped = [];
	let opened = 0;
	tab.addEventListener("click", () => opened++);
	dragTab(pointer("pointerdown", 176), tab, el, (to) => dropped.push(to));
	dispatchEvent(pointer("pointermove", 179));
	dispatchEvent(pointer("pointerup", 179));
	tab.dispatchEvent(new Event("click", { bubbles: true }));
	expect([dropped, opened]).toEqual([[], 1]);
	dragTab(pointer("pointerdown", 176), tab, el, (to) => dropped.push(to));
	dispatchEvent(pointer("pointermove", 60));
	dispatchEvent(Object.assign(new Event("keydown", { cancelable: true }), { key: "Escape" }));
	dispatchEvent(pointer("pointerup", 60));
	expect([dropped, tab.style.transform]).toEqual([[], ""]);
});
