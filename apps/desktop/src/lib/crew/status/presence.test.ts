// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { inLocale } from "../../../../test/locale.ts";
import { type PresenceInput, presenceLabel, presenceOf, STALE_MS } from "./presence.ts";

const NOW = 1_000_000_000_000;
const base: PresenceInput = { state: "idle", now: NOW };

// One vocabulary for the row, the first mate, the chat header and the board cards: this table is what they all say.
describe("presenceOf", () => {
	const table: [string, PresenceInput, object][] = [
		["idle", base, { kind: "idle" }],
		["queued tasks wait", { ...base, queued: 3 }, { kind: "queued", count: 3 }],
		["working with no step yet", { ...base, state: "working" }, { kind: "working" }],
		[
			"working says the step it is on",
			{ ...base, state: "working", step: "Read /a/b.ts" },
			{ kind: "working", step: "Read /a/b.ts" },
		],
		[
			"needs you counts what waits",
			{ ...base, state: "needs_you", needs: 2 },
			{ kind: "needs_you", count: 2 },
		],
		["needs you is at least one", { ...base, state: "needs_you" }, { kind: "needs_you", count: 1 }],
		["the last task failed", { ...base, lastState: "failed" }, { kind: "failed" }],
		["a done last task is just idle", { ...base, lastState: "done" }, { kind: "idle" }],
		["paused", { ...base, status: "paused" }, { kind: "paused" }],
		["archived", { ...base, status: "archived" }, { kind: "archived" }],
		["its server does not answer", { ...base, serverOk: false }, { kind: "offline" }],
		["a state a newer server added", { ...base, state: "unknown" }, { kind: "unknown" }],
		["a message is on its way", { ...base, starting: "starting" }, { kind: "starting", slow: false }],
		["no sign of it for too long", { ...base, starting: "slow" }, { kind: "starting", slow: true }],
		[
			"working but silent past the limit is stale",
			{ ...base, state: "working", activityAt: NOW - STALE_MS - 1 },
			{ kind: "stale" },
		],
		[
			"working and recently active is working",
			{ ...base, state: "working", activityAt: NOW - STALE_MS + 1000 },
			{ kind: "working" },
		],
	];
	for (const [name, input, want] of table) test(name, () => expect(presenceOf(input)).toEqual(want));

	// The more urgent wins, so a surface never says "Working" of a crewmate that is out of reach or archived.
	const precedence: [string, PresenceInput, string][] = [
		["offline beats archived", { ...base, serverOk: false, status: "archived" }, "offline"],
		["archived beats needs you", { ...base, status: "archived", state: "needs_you" }, "archived"],
		["paused beats working", { ...base, status: "paused", state: "working" }, "paused"],
		["needs you beats working", { ...base, state: "needs_you", starting: "starting" }, "needs_you"],
		["starting beats working", { ...base, state: "working", starting: "starting" }, "starting"],
		["working beats failed", { ...base, state: "working", lastState: "failed" }, "working"],
		["failed beats queued", { ...base, lastState: "failed", queued: 2 }, "failed"],
	];
	for (const [name, input, kind] of precedence) test(name, () => expect(presenceOf(input).kind).toBe(kind));
});

describe("presenceLabel", () => {
	test("English words, the live step in place of Working, the count of what is queued", () => {
		expect(presenceLabel({ kind: "idle" })).toBe("Idle");
		expect(presenceLabel({ kind: "working" })).toBe("Working");
		expect(presenceLabel({ kind: "working" }, "Reading app.ts")).toBe("Reading app.ts");
		expect(presenceLabel({ kind: "needs_you", count: 1 })).toBe("Waiting for you");
		expect(presenceLabel({ kind: "queued", count: 3 })).toBe("3 queued");
		expect(presenceLabel({ kind: "starting", slow: false })).toBe("Starting…");
		expect(presenceLabel({ kind: "starting", slow: true })).toBe("Still starting…");
		expect(presenceLabel({ kind: "paused" })).toBe("Paused");
		expect(presenceLabel({ kind: "offline" })).toBe("Offline");
		expect(presenceLabel({ kind: "failed" })).toBe("Failed");
	});

	test("pt-BR has its own words for every presence", async () => {
		await inLocale("pt-BR", () => {
			const all = [
				presenceLabel({ kind: "idle" }),
				presenceLabel({ kind: "queued", count: 2 }),
				presenceLabel({ kind: "starting", slow: true }),
				presenceLabel({ kind: "stale" }),
				presenceLabel({ kind: "failed" }),
				presenceLabel({ kind: "offline" }),
			];
			expect(presenceLabel({ kind: "queued", count: 2 })).toBe("2 na fila");
			expect(presenceLabel({ kind: "failed" })).toBe("Falhou");
			expect(new Set(all).size).toBe(all.length);
		});
	});
});
