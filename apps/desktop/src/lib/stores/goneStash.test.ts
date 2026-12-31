// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { GONE_KEPT, stash, unstash } from "./goneStash.ts";
import { sweepWindow, unplace } from "./windows.ts";
import { emptyDoc, type Doc, type Worktree } from "./workspaceTypes.ts";

const tab = (id, worktreeId, groupId = "g1") => ({
	id,
	worktreeId,
	groupId,
	kind: "terminal",
	label: "Terminal",
	createdAt: 1,
});
/** A project with a worktree, their tabs in one pane, and another project. */
function doc(): Doc {
	const d = emptyDoc();
	d.worktrees = [
		{ id: "shop", repoId: "shop", name: "shop" },
		{ id: "fix", repoId: "shop", name: "fix" },
		{ id: "blog", repoId: "blog", name: "blog" },
	];
	d.tabs = [tab("t1", "shop"), tab("t2", "fix"), tab("t3", "blog", "g2")];
	d.groups = [
		{ id: "g1", worktreeId: "shop", activeTab: "t2", order: ["t1", "t2"] },
		{ id: "g2", worktreeId: "blog", activeTab: "t3", order: ["t3"] },
	];
	d.layouts = { shop: { type: "leaf", group: "g1" }, blog: { type: "leaf", group: "g2" } };
	d.focusedGroup = { shop: "g1", blog: "g2" };
	d.closed = {
		shop: [
			{ kind: "editor", path: "a", worktreeId: "shop" },
			{ kind: "editor", path: "b", worktreeId: "fix" },
		],
	};
	d.urlHistory = { fix: ["http://a.test"] };
	return d;
}

/** What the store does when these worktrees leave the registry. */
function drop(d: Doc, ids: string[]) {
	stash(d, ids);
	for (const id of ids) {
		const gone = new Set(d.tabs.filter((t) => t.worktreeId === id).map((t) => t.id));
		d.tabs = d.tabs.filter((t) => t.worktreeId !== id);
		unplace(d, "shop", gone);
		if (d.closed.shop) d.closed.shop = d.closed.shop.filter((c) => (c.worktreeId ?? "shop") !== id);
		d.worktrees = d.worktrees.filter((w) => w.id !== id);
		delete d.urlHistory[id];
		sweepWindow(d, "shop");
	}
}
const ids = (list) => list.map((x) => x.id).sort();

test("an undone removal of a worktree brings its tabs back into the project's window, beside the others", () => {
	const d = doc();
	drop(d, ["fix"]);
	expect(d.groups[0].order).toEqual(["t1"]);
	unstash(d, ["fix"]);
	expect(d.groups[0].order).toEqual(["t1", "t2"]);
	expect(d.tabs.find((t) => t.id === "t2")).toMatchObject({ worktreeId: "fix", groupId: "g1" });
	expect(d.closed.shop.map((c) => c.path).sort()).toEqual(["a", "b"]);
	expect(d.urlHistory).toEqual({ fix: ["http://a.test"] });
	expect(d.gone).toEqual({});
});

test("an undone removal of a whole project brings its window back as it was", () => {
	const d = doc();
	const before = JSON.parse(JSON.stringify(d)) as Doc;
	drop(d, ["shop", "fix"]);
	expect([ids(d.tabs), ids(d.groups), Object.keys(d.layouts)]).toEqual([["t3"], ["g2"], ["blog"]]);
	unstash(d, ["shop", "fix"]);
	expect(ids(d.tabs)).toEqual(ids(before.tabs));
	expect(d.groups.find((g) => g.id === "g1")).toEqual(before.groups[0]);
	expect(d.layouts).toEqual(before.layouts);
	expect(d.closed.shop.map((c) => c.path).sort()).toEqual(["a", "b"]);
	expect(d.gone).toEqual({});
});

test("the main checkout back on its own keeps only the tabs that came with it", () => {
	const d = doc();
	drop(d, ["shop", "fix"]);
	unstash(d, ["shop"]);
	expect(d.groups.find((g) => g.id === "g1")).toMatchObject({ order: ["t1"], activeTab: "t1" });
	unstash(d, ["fix"]);
	expect(d.groups.find((g) => g.id === "g1").order).toEqual(["t1", "t2"]);
});

test("a worktree with nothing to lose is not stashed, and the stash is bounded", () => {
	const d = doc();
	d.worktrees.push({ id: "empty", name: "e" } as Worktree);
	stash(d, ["empty"]);
	expect(d.gone).toEqual({});
	for (let i = 0; i <= GONE_KEPT; i++) {
		d.worktrees.push({ id: `x${i}`, comment: "keep" } as Worktree);
		stash(d, [`x${i}`], i);
	}
	expect(Object.keys(d.gone)).toHaveLength(GONE_KEPT);
	expect(d.gone.x0).toBeUndefined();
});
