// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { orderWork, shortBranch, twinNames } from "./work.ts";

const row = (id, state, since, name = id) => ({ tab: { id }, state, since, name });
const ids = (rows) => rows.map((r) => r.tab.id);

test("what waits comes first, then what works, then the rest by last use", () => {
	const rows = [
		row("shell", null, 90),
		row("done", "done", 50),
		row("busy", "working", 10),
		row("asks", "blocked", 1),
		row("waits", "waiting", 2),
	];
	expect(ids(orderWork(rows, null))).toEqual(["waits", "asks", "busy", "shell", "done"]);
});

test("under the pointer nothing moves: a new row goes last and a closed one just leaves", () => {
	const frozen = ["a", "b", "c"];
	const rows = [row("b", "blocked", 9), row("c", "done", 8), row("new", "waiting", 99)];
	expect(ids(orderWork(rows, frozen))).toEqual(["b", "c", "new"]);
});

test("only names said twice are twins, and a branch is said by its last part", () => {
	expect([...twinNames([{ name: "Claude" }, { name: "omp" }, { name: "Claude" }])]).toEqual(["Claude"]);
	expect(shortBranch("ana/feat/cart")).toBe("cart");
	expect(shortBranch("main")).toBe("main");
});
