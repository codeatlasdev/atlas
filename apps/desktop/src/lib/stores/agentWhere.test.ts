// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1439: the interface always says where an agent works, and follows it when it moves to another worktree.
import { describe, expect, test } from "bun:test";
import { agentPlace } from "./agentWhere.ts";

const wt = (id, path, hostId) => ({ id, path, hostId, repoId: "shop" });
const main = wt("shop", "/code/shop");
const fix = wt("fix", "/code/shop-fix");
const nested = wt("in", "/code/shop/.worktrees/in");
const all = [main, fix, nested];
const tab = { worktreeId: "shop" };

describe("agentPlace", () => {
	test("an agent that has not touched a repository yet works where its tab opened", () => {
		expect(agentPlace(tab, undefined, all)).toEqual({ worktreeId: "shop", moved: false });
		expect(agentPlace(tab, null, all)).toEqual({ worktreeId: "shop", moved: false });
	});

	test("work inside another worktree of the list is a move to it", () => {
		expect(agentPlace(tab, "/code/shop-fix", all)).toEqual({ worktreeId: "fix", moved: true });
		expect(agentPlace(tab, "/code/shop", all)).toEqual({ worktreeId: "shop", moved: false });
	});

	test("a worktree nested in the main checkout is itself, not the main checkout", () => {
		expect(agentPlace(tab, "/code/shop/.worktrees/in", all)).toEqual({ worktreeId: "in", moved: true });
	});

	test("macOS spellings of a folder are one folder", () => {
		const tmp = [wt("a", "/tmp/r"), wt("b", "/private/tmp/r-b")];
		expect(agentPlace({ worktreeId: "a" }, "/private/tmp/r", tmp).moved).toBe(false);
		expect(agentPlace({ worktreeId: "a" }, "/tmp/r-b/", tmp)).toEqual({ worktreeId: "b", moved: true });
	});

	test("a checkout Atlas does not list is reported by its folder", () => {
		expect(agentPlace(tab, "/code/shop-new", all)).toEqual({
			worktreeId: null,
			moved: true,
			folder: "/code/shop-new",
		});
	});

	test("the same path on another computer is not this worktree", () => {
		const remote = [main, wt("r", "/code/shop-fix", "ssh:box")];
		expect(agentPlace(tab, "/code/shop-fix", remote).worktreeId).toBe(null);
	});
});
