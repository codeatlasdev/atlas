// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { figures, hasValueCap, partials, presetEntry, presetOf, withMain } from "./digest.ts";

// The reports are what a real hostd's `crew_value` and `crew_digest_list` answered (crates/atlas-host/src/crew/tests/digest.rs,
// `digest_fixtures_are_real_payloads`): Ana's engine reports usage and a merged pull request, Bia runs her agent in a
// terminal and her approval file lost its oldest lines.
const fixtures = join(import.meta.dir, "../../../../../mobile/test/fixtures");
const read = (n: string) => JSON.parse(readFileSync(join(fixtures, n), "utf8"));
const full = read("crew_value.json");
const terminal = read("crew_value_terminal.json");

describe("figures", () => {
	test("a full report has a line for every section it holds", () => {
		const ids = figures(full).map((f) => f.id);
		expect(ids).toEqual(
			expect.arrayContaining(["counts", "failed", "prs", "gate", "approvals", "tokens", "cost", "waits"]),
		);
		const counts = figures(full).find((f) => f.id === "counts").v;
		expect(counts).toEqual({ done: 2, quiet: 1, failed: 1, needs: 0 });
		const prs = figures(full).find((f) => f.id === "prs").v;
		expect(prs).toMatchObject({ n: 1, merged: 1, unknown: 0 });
	});

	test("a crewmate with no recorded usage has no tokens or cost line, never a zero", () => {
		const ids = figures(terminal).map((f) => f.id);
		expect(terminal.spend).toBeUndefined();
		expect(ids).not.toContain("tokens");
		expect(ids).not.toContain("cost");
		// And nothing was invented for the work it did not do.
		expect(ids).not.toContain("prs");
		expect(ids).not.toContain("gate");
	});

	test("the cost says how many turns it covers", () => {
		const cost = figures(full).find((f) => f.id === "cost").v;
		expect(cost).toEqual({ usd: "0.01", usd_turns: 1, turns: 1 });
	});

	test("a source that lost its oldest lines is named with the first moment it covers", () => {
		expect(partials(full)).toEqual([{ source: "approvals.jsonl", from: expect.any(Number) }]);
		expect(partials(read("crew_value_terminal.json")).length).toBe(1);
	});

	test("what the report never claims is named, and is a key nowhere", () => {
		expect(full.not_measured).toEqual(expect.arrayContaining(["time_saved", "value_usd"]));
		const keys: string[] = [];
		const walk = (v) =>
			v && typeof v === "object" && Object.entries(v).forEach(([k, x]) => (keys.push(k), walk(x)));
		walk(full);
		for (const n of full.not_measured) expect(keys).not.toContain(n);
	});
});

describe("the digest this screen manages", () => {
	test("daily and weekly at a time are cron the server checks, in the zone given", () => {
		expect(presetEntry("daily", "08:05", "America/Sao_Paulo")).toEqual({
			id: "main",
			cron: "5 8 * * *",
			tz: "America/Sao_Paulo",
			scope: { kind: "crew" },
			enabled: true,
		});
		expect(presetEntry("weekly", "21:30").cron).toBe("30 21 * * 1");
		expect(presetEntry("daily", "25:00")).toBeNull();
		expect(presetEntry("daily", "8")).toBeNull();
	});

	test("the shapes the screen writes are read back; any other cron is not a preset", () => {
		expect(presetOf("5 8 * * *")).toEqual({ preset: "daily", time: "08:05" });
		expect(presetOf("30 21 * * 1")).toEqual({ preset: "weekly", time: "21:30" });
		expect(presetOf("*/5 * * * *")).toBeNull();
		expect(presetOf("0 8 * * 1-5")).toBeNull();
		expect(presetOf("61 8 * * *")).toBeNull();
	});

	test("setting or clearing it keeps the digests made another way", () => {
		const other = { id: "weekly-team", cron: "0 9 * * 1", scope: { kind: "group", id: "g" }, enabled: true };
		const mine = presetEntry("daily", "08:00");
		expect(withMain([other], mine)).toEqual([other, mine]);
		expect(withMain([other, mine], presetEntry("weekly", "09:00")).map((d) => d.id)).toEqual([
			"weekly-team",
			"main",
		]);
		expect(withMain([other, mine], null)).toEqual([other]);
	});

	test("a server lists the capability, or the screen is not shown", () => {
		expect(hasValueCap(["crew", "crew_value"])).toBe(true);
		expect(hasValueCap(["crew"])).toBe(false);
		expect(hasValueCap(undefined)).toBe(false);
	});
});

describe("the digests made", () => {
	test("each carries the report it sent", () => {
		const list = read("crew_digest_list.json");
		expect(list.entries[0].sent).toBe(true);
		expect(figures(list.entries[0].report).find((f) => f.id === "counts")).toBeTruthy();
	});

	test("the configuration shows when the next one is made", () => {
		const get = read("crew_digest_get.json");
		expect(get.digests[0]).toMatchObject({ id: "daily", cron: "0 8 * * *" });
		expect(typeof get.digests[0].next_fire).toBe("number");
		expect(get.lookup).toBe(true);
	});
});
