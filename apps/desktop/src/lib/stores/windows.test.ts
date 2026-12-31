// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { placeLoose, rehome, sweepWindow, unplace, windowTabs } from "./windows.ts";
import { emptyDoc } from "./workspaceTypes.ts";

const copy = (id, repoId = "shop") => ({ id, repoId, path: `/${id}`, name: id, isMain: id === repoId });
const tab = (id, worktreeId, groupId) => ({
	id,
	worktreeId,
	groupId,
	kind: "editor",
	label: id,
	createdAt: 0,
});
/** The shop with one worktree, side by side in two panes, and another project. */
function doc() {
	const d = emptyDoc();
	d.worktrees = [copy("shop"), copy("fix"), copy("blog", "blog")];
	d.tabs = [
		tab("main", "shop", "a"),
		tab("fixed", "fix", "a"),
		tab("more", "fix", "b"),
		tab("post", "blog", "c"),
	];
	d.groups = [
		{ id: "a", worktreeId: "shop", activeTab: "fixed", order: ["main", "fixed"] },
		{ id: "b", worktreeId: "shop", activeTab: "more", order: ["more"] },
		{ id: "c", worktreeId: "blog", activeTab: "post", order: ["post"] },
	];
	const leaf = (group) => ({ type: "leaf", group });
	d.layouts = {
		shop: { type: "split", dir: "h", ratio: 0.5, first: leaf("a"), second: leaf("b") },
		blog: leaf("c"),
	};
	d.focusedGroup = { shop: "a", blog: "c" };
	d.recentTabs = { shop: ["fixed", "main", "more"], blog: ["post"] };
	return d;
}
const orders = (d) => Object.fromEntries(d.groups.map((g) => [g.id, g.order]));

test("a project's window holds the tabs of all its copies, and no other project's", () => {
	expect(windowTabs(doc(), "shop").map((t) => t.id)).toEqual(["main", "fixed", "more"]);
	expect(windowTabs(doc(), "blog").map((t) => t.id)).toEqual(["post"]);
});

test("taking tabs out puts the neighbour in front, forgets them in the history and drops the pane they emptied", () => {
	const d = doc();
	unplace(d, "shop", new Set(["fixed", "more"]));
	expect(orders(d)).toEqual({ a: ["main"], c: ["post"] });
	expect(d.groups.map((g) => g.activeTab)).toEqual(["main", "post"]);
	expect(d.recentTabs.shop).toEqual(["main"]);
	// A pane with nothing left goes: Cmd+W does nothing in an empty one.
	expect(d.layouts.shop).toEqual({ type: "leaf", group: "a" });
});

test("a tab with no pane goes to the end of the first one; a window that has none is made", () => {
	const d = doc();
	d.tabs.push(tab("lost", "fix", "gone"));
	placeLoose(d, "shop");
	expect(orders(d).a).toEqual(["main", "fixed", "lost"]);
	expect(d.tabs.at(-1).groupId).toBe("a");

	d.worktrees.push(copy("new", "new"));
	d.tabs.push(tab("first", "new", ""));
	placeLoose(d, "new");
	const g = d.groups.at(-1);
	expect([g.worktreeId, g.order, g.activeTab]).toEqual(["new", ["first"], "first"]);
	expect([d.layouts.new, d.focusedGroup.new]).toEqual([{ type: "leaf", group: g.id }, g.id]);
});

test("a copy that turns out to be of another project takes its tabs there", () => {
	const d = doc();
	d.worktrees[1].repoId = "blog";
	d.closed = {
		shop: [
			{ kind: "editor", path: "m" },
			{ kind: "editor", path: "f", worktreeId: "fix" },
		],
	};
	rehome(d, "fix", "shop");
	expect(d.closed).toEqual({
		shop: [{ kind: "editor", path: "m" }],
		blog: [{ kind: "editor", path: "f", worktreeId: "fix" }],
	});
	expect(orders(d)).toEqual({ a: ["main"], c: ["post", "fixed", "more"] });
	expect(windowTabs(d, "blog").every((t) => t.groupId === "c")).toBe(true);
	expect(d.layouts.shop).toBeDefined();
});

test("a window goes with the last copy of its project, not before", () => {
	const d = doc();
	d.worktrees = d.worktrees.filter((w) => w.id !== "shop");
	sweepWindow(d, "shop");
	expect(d.layouts.shop).toBeDefined();
	d.worktrees = d.worktrees.filter((w) => w.id !== "fix");
	sweepWindow(d, "shop");
	expect(Object.keys(d.layouts)).toEqual(["blog"]);
	expect(d.groups.map((g) => g.id)).toEqual(["c"]);
	expect([d.focusedGroup, d.recentTabs]).toEqual([{ blog: "c" }, { blog: ["post"] }]);
});

// An older file has no `repoId`: its worktree is found to be of the shop as the registry is read.
test("a copy alone in its window takes the whole window to a project that has none: splits, history, what was closed", () => {
	const d = doc();
	d.worktrees = [copy("fix"), copy("blog", "blog")];
	for (const t of d.tabs) if (t.worktreeId === "shop") t.worktreeId = "fix";
	const at = (id) => ({ layout: d.layouts[id], focused: d.focusedGroup[id], recent: d.recentTabs[id] });
	const was = at("shop");
	for (const g of d.groups) if (g.worktreeId === "shop") g.worktreeId = "fix";
	for (const key of ["layouts", "focusedGroup", "recentTabs"])
		((d[key].fix = d[key].shop), delete d[key].shop);
	d.closed = { fix: [{ kind: "editor", path: "m" }] };
	rehome(d, "fix", "fix");
	expect(at("shop")).toEqual(was);
	expect(at("fix")).toEqual({ layout: undefined, focused: undefined, recent: undefined });
	expect(d.groups.filter((g) => g.worktreeId === "shop").map((g) => g.order)).toEqual([
		["main", "fixed"],
		["more"],
	]);
	expect(d.closed).toEqual({ shop: [{ kind: "editor", path: "m", worktreeId: "fix" }] });
});
