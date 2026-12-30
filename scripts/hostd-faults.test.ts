import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { measured, FAULTS, judge, locate, missing } from "./hostd-faults.ts";

const root = join(import.meta.dir, "..");

describe("the fault list", () => {
	test("every test it names exists", () => {
		expect(missing(FAULTS, root)).toEqual([]);
	});

	test("a test that is gone fails the run, on every system", () => {
		const gone = [{ id: "x", fault: "x", tests: ["keeper::no_such_test"] }];
		expect(missing(gone, root)).toEqual(["keeper::no_such_test"]);
		const r = judge(gone, "linux", missing(gone, root), {});
		expect([r.ok, r.faults[0]!.status]).toEqual([false, "missing"]);
	});

	test("every number a fault reports has a limit on macOS and on Linux", () => {
		const budgets = JSON.parse(readFileSync(join(root, "scripts/hostd-budgets.json"), "utf8"));
		const reported = FAULTS.flatMap((f) => f.budgets ?? []).sort();
		for (const os of ["macos", "linux"]) expect(Object.keys(budgets[os]).sort(), os).toEqual(reported);
	});

	for (const doc of ["docs/architecture.md", "docs/pt-BR/architecture.md"]) {
		test(`${doc}: the table names only tests that exist, and every fault's`, () => {
			const lines = readFileSync(join(root, doc), "utf8").split("\n");
			const from = lines.findIndex((l) => /^\| (What happens|O que acontece) \|/.test(l)) + 2;
			const rows = lines.slice(from, lines.indexOf("", from));
			const known = new Set(FAULTS.flatMap((f) => f.tests).map((t) => locate(t).fn));
			const named = new Set<string>();
			for (const row of rows) {
				const cell = row.split("|").at(-2)!;
				const tests = [...cell.matchAll(/`([a-z0-9]+(?:_[a-z0-9]+)+)`/g)].map((m) => m[1]!);
				expect(tests.filter((t) => !known.has(t)), row).toEqual([]);
				expect(tests.length > 0 || /by hand|à mão|none|nenhum/.test(cell), row).toBe(true);
				for (const t of tests) named.add(t);
			}
			const unnamed = FAULTS.filter((f) => f.id !== "measures" && f.id !== "budgets" && !f.tests.some((t) => named.has(locate(t).fn)));
			expect(unnamed.map((f) => f.id)).toEqual([]);
		});
	}
});

describe("judging a run", () => {
	const faults = [{ id: "k", fault: "k", tests: ["keeper::a", "host:care/health::b"], budgets: ["mb"] }];
	const budgets = { mb: { limit: 40, last_good: 30, unit: "MB" } };
	const pass = "        PASS [   1.200s] (1/2) atlas-cli::hostd keeper::a\n        PASS [   0.010s] (2/2) atlas-host care::health::tests::b\n";

	test("passes when every test ran and passed and the budget holds", () => {
		expect(judge(faults, "macos", [], budgets, `${pass}BUDGET mb 39.5\n`).ok).toBe(true);
	});

	test("over the limit fails with the number, the limit and the last good value", () => {
		const r = judge(faults, "macos", [], budgets, `${pass}  BUDGET mb 41\n`);
		expect(r.ok).toBe(false);
		expect(r.budgets).toEqual([{ id: "mb", value: 41, limit: 40, last_good: 30, unit: "MB", ok: false }]);
	});

	test("a test that did not run, or a budget that was not reported, is a failure", () => {
		expect(judge(faults, "macos", [], {}, pass.split("\n")[0]).faults[0]!.status).toBe("fail");
		expect(judge(faults, "macos", [], budgets, pass).ok).toBe(false);
	});
});

// A loaded machine only ever slows hostd down: a time is judged by its best repeat, memory and CPU by the worst.
test("over repeats a time keeps the best and memory the worst", () => {
	const m = measured("BUDGET start_ms 900\nBUDGET footprint_mb 9\nBUDGET start_ms 270\nBUDGET footprint_mb 12\n");
	expect([m.get("start_ms"), m.get("footprint_mb")]).toEqual([270, 12]);
});
