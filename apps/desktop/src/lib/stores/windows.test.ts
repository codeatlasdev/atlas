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

test("taking tabs out puts the neighbour in front, and forgets them in the history", () => {
	const d = doc();
	unplace(d, "shop", new Set(["fixed", "more"]));
	expect(orders(d)).toEqual({ a: ["main"], b: [], c: ["post"] });
	expect(d.groups.map((g) => g.activeTab)).toEqual(["main", null, "post"]);
	expect(d.recentTabs.shop).toEqual(["main"]);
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
	rehome(d, "fix", "shop");
	expect(orders(d)).toEqual({ a: ["main"], b: [], c: ["post", "fixed", "more"] });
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
