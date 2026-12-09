// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract (R14, #711): the Audit section and the store read the real `crew_audit_verify` and `crew_audit_head` replies.
// The fixture is written by the Rust serializer (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::audit_chain),
// never by hand.
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../../testdata/crew/crew_audit_chain.json" with { type: "json" };
import {
	acceptHistory,
	applyHead,
	hasAuditChainCap,
	headArgs,
	loadPins,
	parseVerify,
	savePins,
} from "./auditChain.ts";

const NOW = 1_800_000_000;

describe("the real replies", () => {
	test("parseVerify reads the report of a crewmate's log", () => {
		const v = parseVerify(fixture.verify);
		expect(v.logs).toHaveLength(1);
		expect(v.logs[0].status).toBe("ok");
		expect(v.logs[0].completeFromStart).toBe(true);
		expect(v.logs[0].lines).toBeGreaterThan(0);
		expect(v.keysExposed).toBe(fixture.verify.keys_exposed === true);
	});

	test("a reply from a server without the command gives no logs", () => {
		expect(parseVerify(undefined).logs).toEqual([]);
		expect(parseVerify({ logs: [{ log: 1 }] }).logs).toEqual([]);
	});

	test("the capability is read from info.caps", () => {
		expect(hasAuditChainCap(["crew", "crew_audit_chain"])).toBe(true);
		expect(hasAuditChainCap(["crew"])).toBe(false);
		expect(hasAuditChainCap(undefined)).toBe(false);
	});
});

describe("owner-side pins", () => {
	const heads = fixture.head.heads;

	test("the first sync pins every head and reports nothing", () => {
		const r = applyHead({ heads, pins: [] }, [], NOW);
		expect(r.changes).toEqual([]);
		expect(r.pins.map((p) => p.log).sort()).toEqual(heads.map((h) => h.log).sort());
		expect(r.pins.every((p) => p.seen === NOW && p.hash.length === 64)).toBe(true);
	});

	test("the arguments carry only the pins of the logs asked about", () => {
		const { pins } = applyHead({ heads, pins: [] }, [], NOW);
		const args = headArgs(["crew"], pins);
		expect(args.logs).toEqual(["crew"]);
		expect(args.pins.every((p) => p.log === "crew")).toBe(true);
		expect(Object.keys(args.pins[0]).sort()).toEqual(["hash", "log", "seq"]);
	});

	test("a pin the server holds moves to the new head", () => {
		const { pins } = applyHead({ heads, pins: [] }, [], NOW);
		const grown = heads.map((h) => ({ ...h, seq: h.seq + 3, hash: "f".repeat(64) }));
		const answer = { heads: grown, pins: pins.map((p) => ({ log: p.log, seq: p.seq, status: "ok" })) };
		const r = applyHead(answer, pins, NOW + 60);
		expect(r.changes).toEqual([]);
		expect(r.pins.find((p) => p.log === grown[0].log).seq).toBe(grown[0].seq);
	});

	// Acceptance: a re-chained or cut log against a stored pin is reported, once loudly, and the warning stays.
	test("a log the server changed is reported, notifies once and keeps its pin until accepted", () => {
		const { pins } = applyHead({ heads, pins: [] }, [], NOW);
		const rewritten = {
			heads: heads.map((h) => ({ ...h, hash: "e".repeat(64) })),
			pins: pins.map((p) => ({ log: p.log, seq: p.seq, status: p.log === "crew" ? "changed" : "ok" })),
		};
		const first = applyHead(rewritten, pins, NOW + 100);
		expect(first.changes).toEqual([
			{
				log: "crew",
				seq: pins.find((p) => p.log === "crew").seq,
				status: "changed",
				since: NOW,
				fresh: true,
			},
		]);
		const kept = first.pins.find((p) => p.log === "crew");
		expect(kept.hash).toBe(pins.find((p) => p.log === "crew").hash);
		expect(kept.alerted).toBe(true);
		// The next sync still says so, without notifying again.
		const second = applyHead(rewritten, first.pins, NOW + 200);
		expect(second.changes[0]).toMatchObject({ log: "crew", fresh: false, since: NOW });
		// A cut tail is the other failure.
		const cut = applyHead(
			{ heads, pins: [{ log: "crew", seq: kept.seq, status: "shorter" }] },
			first.pins,
			NOW + 300,
		);
		expect(cut.changes[0].status).toBe("shorter");
		// Accepting forgets the failed pin; the next sync pins what the server has now.
		const accepted = acceptHistory(first.pins, ["crew"]);
		expect(accepted.some((p) => p.log === "crew")).toBe(false);
		const after = applyHead({ heads: rewritten.heads, pins: [] }, accepted, NOW + 400);
		expect(after.changes).toEqual([]);
		expect(after.pins.find((p) => p.log === "crew").hash).toBe("e".repeat(64));
	});

	test("a deleted crewmate loses its pin without a warning", () => {
		const { pins } = applyHead({ heads, pins: [] }, [], NOW);
		const gone = pins.find((p) => p.log !== "crew") ?? pins[0];
		const r = applyHead(
			{ heads: [], pins: [{ log: gone.log, seq: gone.seq, status: "no_log" }] },
			pins,
			NOW + 1,
		);
		expect(r.changes).toEqual([]);
		expect(r.pins.some((p) => p.log === gone.log && p.seq === gone.seq)).toBe(false);
	});

	test("pins round-trip through storage and a damaged entry is ignored", () => {
		const store = new Map();
		const storage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) };
		const { pins } = applyHead({ heads, pins: [] }, [], NOW);
		savePins(storage, "ssh:a@b", pins);
		expect(loadPins(storage, "ssh:a@b")).toEqual(pins);
		expect(loadPins(storage, "other")).toEqual([]);
		store.set("crew:audit-pins:x", "{not json");
		expect(loadPins(storage, "x")).toEqual([]);
		store.set("crew:audit-pins:y", JSON.stringify([{ log: "crew" }, ...pins]));
		expect(loadPins(storage, "y")).toEqual(pins);
	});
});
