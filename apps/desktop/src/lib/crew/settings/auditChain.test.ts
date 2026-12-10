// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract (R14, #711): the Audit section and the store read the real `crew_audit_verify` and `crew_audit_head` replies.
// The fixture is written by the Rust serializer (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::audit_chain),
// never by hand.
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../../testdata/crew/crew_audit_chain.json" with { type: "json" };
import proofFixture from "../../../../../../testdata/crew/crew_audit_proof.json" with { type: "json" };
import {
	acceptHistory,
	applyHead,
	checkProof,
	judgePins,
	keyState,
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

// M2: the pin is judged from the lines the server returned, never from the verdict it states.
describe("the proof is checked on this computer", () => {
	const { pin, lines, head } = proofFixture;
	const proof = { lines, truncated: false };

	test("the real lines from the pin to the head prove it", async () => {
		expect(await checkProof(pin, proof, head)).toBe("ok");
		expect(await checkProof(pin, { lines: [], truncated: false }, pin)).toBe("ok");
	});

	test("an edited, dropped or re-chained line is a change, whatever the server says", async () => {
		const edited = [lines[0], lines[1].replace('"seq"', '"x":1,"seq"'), ...lines.slice(2)];
		expect(await checkProof(pin, { lines: edited, truncated: false }, head)).toBe("changed");
		expect(await checkProof(pin, { lines: [lines[0], lines[2]], truncated: false }, head)).toBe("changed");
		expect(await checkProof({ ...pin, hash: "0".repeat(64) }, proof, head)).toBe("changed");
		expect(await checkProof(pin, proof, { ...head, hash: "0".repeat(64) })).toBe("changed");
		expect(await checkProof(pin, { lines: [], truncated: false }, head)).toBe("changed");
	});

	test("more lines than a proof carries is not ok", async () => {
		expect(await checkProof(pin, { lines: [], truncated: true }, head)).toBe("too_long");
	});

	test("judgePins replaces an ok that has no proof, keeps no_log and aged_out", async () => {
		const pins = [{ ...pin, seen: NOW }];
		const heads = [{ log: pin.log, seq: head.seq, hash: head.hash }];
		const ask = (status, p) =>
			judgePins({ heads, pins: [{ log: pin.log, seq: pin.seq, status, proof: p }] }, pins);
		expect((await ask("ok", proof)).pins[0].status).toBe("ok");
		expect((await ask("ok", null)).pins[0].status).toBe("changed");
		expect((await ask("ok", { lines: lines.slice(0, 2), truncated: false })).pins[0].status).toBe("changed");
		expect((await ask("ok", { lines: [], truncated: true })).pins[0].status).toBe("too_long");
		expect((await ask("aged_out", null)).pins[0].status).toBe("aged_out");
		expect((await ask("no_log", null)).pins[0].status).toBe("no_log");
		const cut = await judgePins(
			{
				heads: [{ log: pin.log, seq: pin.seq - 1, hash: "a".repeat(64) }],
				pins: [{ log: pin.log, seq: pin.seq, status: "ok" }],
			},
			pins,
		);
		expect(cut.pins[0].status).toBe("shorter");
	});

	// M1 on the client: a log re-chained from just past the pin is reported, not re-pinned in silence.
	test("aged_out and too_long are reported and keep the pin", () => {
		const { pins } = applyHead({ heads: fixture.head.heads, pins: [] }, [], NOW);
		for (const status of ["aged_out", "too_long"]) {
			const r = applyHead(
				{
					heads: fixture.head.heads,
					pins: [{ log: "crew", seq: pins.find((p) => p.log === "crew").seq, status }],
				},
				pins,
				NOW + 1,
			);
			expect(r.changes[0]).toMatchObject({ log: "crew", status, fresh: true });
			expect(r.pins.find((p) => p.log === "crew").hash).toBe(pins.find((p) => p.log === "crew").hash);
		}
	});
});

test("the signing key is pinned: another key is a change, no key is nothing", () => {
	expect(keyState(null, undefined)).toBe("none");
	expect(keyState(null, "SHA256:a")).toBe("first");
	expect(keyState("SHA256:a", "SHA256:a")).toBe("same");
	expect(keyState("SHA256:a", "SHA256:b")).toBe("changed");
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
				hash: pins.find((p) => p.log === "crew").hash,
				status: "changed",
				head: { seq: heads[0].seq, hash: "e".repeat(64) },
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
