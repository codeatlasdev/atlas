// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { doingOf, doingWords, ringOf } from "./doing.ts";

const project = (id, extra = {}) => ({ id, parent: null, running: false, ...extra });
const up = (...states) => ({ mode: "up", services: states.map((state, i) => ({ name: `s${i}`, state })) });
const agent = (repoId, state) => ({ repoId, state });
const none = () => false;

test("a project says what its worktrees do too, and one where nothing happens says nothing", () => {
	const doing = doingOf(
		[
			project("shop", { running: true }),
			project("shop-coupon", { parent: "shop", running: true }),
			project("api"),
		],
		{ shop: up("running"), "shop-coupon": up("running", "failed") },
		[agent("shop", "working"), agent("shop", "idle"), agent("shop", "working")],
		none,
	);
	expect([...doing.keys()]).toEqual(["shop"]);
	expect(doing.get("shop")).toEqual({ waiting: 0, working: 2, unread: false, services: "fail" });
	expect(ringOf(doing.get("api"))).toBeUndefined();
	expect(doingWords(doing.get("api"))).toEqual([]);
});

test("who waits for the person is said before who works, and what ended only when nothing else goes on", () => {
	const of = (agents, unread = none) => doingOf([project("shop")], {}, agents, unread).get("shop");
	expect(ringOf(of([agent("shop", "working"), agent("shop", "blocked")]))).toBe("waiting");
	expect(ringOf(of([agent("shop", "working")], () => true))).toBe("working");
	const over = of([agent("shop", "done")], () => true);
	expect([ringOf(over), doingWords(over)]).toEqual(["done", ["finished"]]);
	expect(doingWords(of([agent("shop", "waiting"), agent("shop", "working")]))).toEqual([
		"1 waits for you",
		"1 working",
	]);
});
