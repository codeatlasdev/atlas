// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract (R14, #711): the Audit section and the store read the real `crew_audit_verify` and `crew_audit_head` replies.
// The fixture is written by the Rust serializer (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::audit_chain),
// never by hand.
import { createHash } from "node:crypto";
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../../testdata/crew/crew_audit_chain.json" with { type: "json" };
import proofFixture from "../../../../../../testdata/crew/crew_audit_proof.json" with { type: "json" };
import {
	acceptAuditChain,
	acceptHistory,
	acceptRowText,
	applyHead,
	changeStatusLabel,
	changeText,
	contradictedChanges,
	checkProof,
	deletedIn,
	isBehind,
	judgePins,
	provenDeletions,
	updateBehind,
	keyState,
	hasAuditChainCap,
	headArgs,
	loadAccepted,
	loadPins,
	parseVerify,
	savePins,
	syncAuditChain,
} from "./auditChain.ts";

const NOW = 1_800_000_000;
const sha = (t) => createHash("sha256").update(t).digest("hex");

/** A chain of `n` lines the way the writer leaves it, and what hostd answers for a pin: a page of 400 lines. */
function longChain(n, extra = {}) {
	const chain = [];
	let prev = "0".repeat(64);
	for (let i = 1; i <= n; i++) {
		const l = JSON.stringify({ kind: "k", seq: i, prev_hash: prev, ...(extra[i] ?? {}) });
		chain.push(l);
		prev = sha(l);
	}
	const head = { log: "crew", seq: n, hash: prev };
	const page = (p, size = 400) => {
		const lines = chain.slice(p.seq - 1, p.seq - 1 + size);
		return {
			heads: [head],
			pins: [{ log: p.log, seq: p.seq, status: "ok", proof: { lines, truncated: p.seq - 1 + size < n } }],
		};
	};
	return { chain, head, page };
}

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
	const status = async (p, pr, h) => (await checkProof(p, pr, h)).status;

	test("the real lines from the pin to the head prove it", async () => {
		expect(await status(pin, proof, head)).toBe("ok");
		expect(await status(pin, { lines: [], truncated: false }, pin)).toBe("ok");
		// The log grew while the proof was read: lines after the head are not looked at.
		expect(await status(pin, { lines: [...lines, lines[lines.length - 1]], truncated: false }, head)).toBe(
			"ok",
		);
	});

	test("an edited, dropped or re-chained line is a change, whatever the server says", async () => {
		const edited = [lines[0], lines[1].replace('"seq"', '"x":1,"seq"'), ...lines.slice(2)];
		expect(await status(pin, { lines: edited, truncated: false }, head)).toBe("changed");
		expect(await status(pin, { lines: [lines[0], lines[2]], truncated: false }, head)).toBe("changed");
		expect(await status({ ...pin, hash: "0".repeat(64) }, proof, head)).toBe("changed");
		expect(await status(pin, proof, { ...head, hash: "0".repeat(64) })).toBe("changed");
		expect(await status(pin, { lines: [], truncated: false }, head)).toBe("changed");
	});

	// L-a: the link cannot be taken off a line that follows a chained one.
	test("a line without prev_hash after a chained pin is a change", async () => {
		const stripped = lines.map((l, i) => {
			if (i !== 1) return l;
			const v = JSON.parse(l);
			delete v.prev_hash;
			return JSON.stringify(v);
		});
		expect(await status(pin, { lines: stripped, truncated: false }, head)).toBe("changed");
	});

	// N3: a page that stops short is asked to go on, from its last line; one that gets nowhere is too long.
	test("a good full page that stops short of the head is more, a page that gets nowhere is too_long", async () => {
		const { chain, head: big } = longChain(1000);
		const start = { seq: 1, hash: sha(chain[0]) };
		const step = await checkProof(start, { lines: chain.slice(0, 400), truncated: true }, big);
		expect(step.more.seq).toBe(400);
		expect(await status(start, { lines: chain.slice(0, 1), truncated: true }, big)).toBe("too_long");
		expect(await status(start, { lines: [], truncated: true }, big)).toBe("too_long");
		// R5-1: a short page that says there is more is no progress, however far it gets.
		expect(await status(start, { lines: chain.slice(0, 399), truncated: true }, big)).toBe("too_long");
		expect(await status(start, { lines: chain.slice(0, 10), truncated: true }, big)).toBe("too_long");
	});

	const asked = (pins, reply, more = async () => ({ heads: [], pins: [] })) => judgePins(reply, pins, more);
	const held = [{ ...pin, seen: NOW }];
	const heads = [{ log: pin.log, seq: head.seq, hash: head.hash }];
	const one = (st, p) => ({ heads, pins: [{ log: pin.log, seq: pin.seq, status: st, proof: p }] });

	test("judgePins replaces an ok that has no proof, keeps aged_out and reads pages", async () => {
		expect((await asked(held, one("ok", proof))).pins[0].status).toBe("ok");
		expect((await asked(held, one("ok", null))).pins[0].status).toBe("changed");
		expect(
			(await asked(held, one("ok", { lines: lines.slice(0, 2), truncated: false }))).pins[0].status,
		).toBe("changed");
		expect((await asked(held, one("ok", { lines: [], truncated: true }))).pins[0].status).toBe("too_long");
		expect((await asked(held, one("aged_out", null))).pins[0].status).toBe("aged_out");
		const cut = await asked(held, {
			heads: [{ log: pin.log, seq: pin.seq - 1, hash: "a".repeat(64) }],
			pins: [{ log: pin.log, seq: pin.seq, status: "ok" }],
		});
		expect(cut.pins[0].status).toBe("shorter");
		// A page at a time: the next page is asked for with the last line of the one before.
		const { chain, head: big, page } = longChain(1000);
		const pages = [];
		const start = [{ log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW }];
		const paged = await judgePins(page(start[0]), start, async (next) => {
			pages.push(next.seq);
			return page(next);
		});
		expect(paged.pins[0].status).toBe("ok");
		expect(pages).toEqual([400, 799]);
		expect(big.seq).toBe(1000);
	});

	// N1: a server that wants a pin to vanish only has to leave it out, or answer no_log.
	test("a pin the server left out, or gave no head for, is a change; no_log needs the crew log's deletion line", async () => {
		expect((await asked(held, { heads, pins: [] })).pins[0].status).toBe("changed");
		expect(
			(await asked(held, { heads: [], pins: [{ log: pin.log, seq: pin.seq, status: "ok", proof }] })).pins[0]
				.status,
		).toBe("changed");
		const gone = { log: "crewmate:c9", seq: 4, hash: "e".repeat(64), seen: NOW };
		const noLog = { log: gone.log, seq: gone.seq, status: "no_log" };
		// Nothing says it was deleted: a log that went missing.
		expect(
			(
				await asked([...held, gone], {
					heads,
					pins: [{ log: pin.log, seq: pin.seq, status: "ok", proof }, noLog],
				})
			).pins[1].status,
		).toBe("changed");
		// The checked proof of the crew log ends with a deletion line that names the pinned line: the pin may go.
		const last = lines[lines.length - 1];
		const deletion = (audit_head, seq = head.seq + 1) =>
			JSON.stringify({
				kind: "crewmate_deleted",
				id: "c9",
				seq,
				audit_head,
				prev_hash: createHash("sha256").update(last).digest("hex"),
			});
		const sha = (t) => createHash("sha256").update(t).digest("hex");
		const decide = async (del) =>
			(
				await asked([...held, gone], {
					heads: [{ log: "crew", seq: head.seq + 1, hash: sha(del) }],
					pins: [
						{ log: "crew", seq: pin.seq, status: "ok", proof: { lines: [...lines, del], truncated: false } },
						noLog,
					],
				})
			).pins.map((p) => p.status);
		expect(await decide(deletion({ seq: gone.seq, hash: gone.hash }))).toEqual(["ok", "no_log"]);
		expect(await decide(deletion({ seq: gone.seq + 5, hash: "f".repeat(64) }))).toEqual(["ok", "no_log"]);
		// R3-2: a deletion the crew user wrote does not do it: it names another line, or no line, or is not ok.
		expect(await decide(deletion({ seq: gone.seq, hash: "f".repeat(64) }))).toEqual(["ok", "changed"]);
		expect(await decide(deletion({ seq: gone.seq - 1, hash: gone.hash }))).toEqual(["ok", "changed"]);
		expect(await decide(deletion(null))).toEqual(["ok", "changed"]);
		expect(deletedIn([deletion({ seq: gone.seq, hash: gone.hash })], "c9", gone, head.seq)).toBe(false);
		expect(deletedIn([deletion({ seq: gone.seq, hash: gone.hash })], "c8", gone, head.seq + 1)).toBe(false);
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

	// L6: every log is pinned on every sync, in batches of what the server answers.
	test("the arguments ask for every head with the first batch of pins", () => {
		const { pins } = applyHead({ heads, pins: [] }, [], NOW);
		const first = headArgs(pins, true);
		expect(first.all).toBe(true);
		expect(Object.keys(first.pins[0]).sort()).toEqual(["hash", "log", "seq"]);
		const next = headArgs(pins, false);
		expect(next.all).toBeUndefined();
		expect(next.logs.sort()).toEqual(pins.map((p) => p.log).sort());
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
		// R3-3: accepting pins the head they were shown, so the next sync proves from it (no unchecked re-pin).
		const accepted = acceptHistory(first.pins, first.changes, NOW + 350);
		expect(accepted.find((p) => p.log === "crew")).toMatchObject({ seq: heads[0].seq, hash: "e".repeat(64) });
		expect(accepted.length).toBe(first.pins.length);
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

	// R3-2: a log that was dropped on a deletion and comes back is a change, not a new log to pin.
	test("a tombstoned log that has a head again is a change and is not pinned", () => {
		const { pins } = applyHead({ heads, pins: [] }, [], NOW);
		const victim = pins.find((p) => p.log !== "crew");
		const dropped = applyHead(
			{ heads: [], pins: [{ log: victim.log, seq: victim.seq, status: "no_log" }] },
			pins,
			NOW + 1,
		);
		expect(dropped.gone).toEqual([victim.log]);
		const back = applyHead({ heads, pins: [] }, dropped.pins, NOW + 2, dropped.gone);
		expect(back.changes.find((c) => c.log === victim.log)).toMatchObject({ status: "changed", fresh: true });
		expect(back.pins.some((p) => p.log === victim.log)).toBe(false);
		expect(back.gone).toContain(victim.log);
	});

	// R4-2: a history far past the pin is proven over a few syncs, each keeping what it proved: no Accept.
	test("a log thousands of lines past the pin is proven over a few syncs", async () => {
		const sha = (t) => createHash("sha256").update(t).digest("hex");
		const N = 14_000;
		const chain = [];
		let prev = "0".repeat(64);
		for (let i = 1; i <= N; i++) {
			const l = JSON.stringify({ kind: "k", seq: i, prev_hash: prev });
			chain.push(l);
			prev = sha(l);
		}
		const head = { log: "crew", seq: N, hash: prev };
		// What hostd answers for a pin: a page of 400 lines from it, `truncated` when more follows.
		const page = (p) => {
			const lines = chain.slice(p.seq - 1, p.seq - 1 + 400);
			return {
				heads: [head],
				pins: [
					{
						log: p.log,
						seq: p.seq,
						status: "ok",
						proof: { lines, truncated: p.seq - 1 + 400 < N },
					},
				],
			};
		};
		let pins = [{ log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW }];
		let syncs = 0;
		while (pins[0].seq < N) {
			syncs++;
			expect(syncs).toBeLessThan(6);
			const judged = await judgePins(page(pins[0]), pins, async (next) => page(next));
			const r = applyHead(judged, pins, NOW + syncs);
			expect(r.changes).toEqual([]);
			expect(r.pins[0].seq).toBeGreaterThan(pins[0].seq);
			pins = r.pins;
		}
		expect(syncs).toBe(2);
		expect(pins[0].hash).toBe(prev);
		// A forged line in the second part is still found.
		chain[13_500] = chain[13_500].replace('"k"', '"x"');
		const start = [{ log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW }];
		const first = applyHead(await judgePins(page(start[0]), start, async (n) => page(n)), start, NOW);
		const second = await judgePins(page(first.pins[0]), first.pins, async (n) => page(n));
		expect(second.pins[0].status).toBe("changed");
	});

	// Info: a pin dropped by a deletion is said, and says when lines never checked went with it.
	test("a pin dropped by a deletion leaves a notice, loud when the deletion names a later line", () => {
		const { pins } = applyHead({ heads, pins: [] }, [], NOW);
		const victim = pins.find((p) => p.log !== "crew");
		const drop = (unproven) =>
			applyHead(
				{ heads: [], pins: [{ log: victim.log, seq: victim.seq, status: "no_log", unproven }] },
				pins,
				NOW + 1,
			);
		expect(drop(false).notices).toEqual([{ log: victim.log, unproven: false, at: NOW + 1 }]);
		expect(drop(true).notices[0].unproven).toBe(true);
	});

	// R5-2: a deletion found in the lines proven so far answers the no_log even while the crew log is only `more`.
	test("a deletion in the part of the crew log proven so far answers the no_log while it is still more", async () => {
		const N = 20_000;
		const H = "e".repeat(64);
		const { chain, page } = longChain(N, {
			4: { kind: "crewmate_deleted", id: "c9", audit_head: { seq: 4, hash: H } },
		});
		const mate = { log: "crewmate:c9", seq: 4, hash: H, seen: NOW };
		const crewPin = { log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW };
		const reply = page(crewPin);
		// Its log is gone: no head, `no_log`.
		reply.pins.push({ log: mate.log, seq: 4, status: "no_log" });
		const first = await judgePins(reply, [crewPin, mate], async (n) => page(n));
		expect(first.pins.map((p) => p.status)).toEqual(["more", "no_log"]);
		expect(first.pins[1].unproven).toBe(false);
		expect(first.keep).toEqual([]);
		const r = applyHead(first, [crewPin, mate], NOW + 1);
		expect(r.notices).toEqual([{ log: mate.log, unproven: false, at: NOW + 1 }]);
		expect(r.changes).toEqual([]);
	});

	// R6-1: a deletion planted while the crewmate's log is alive is not kept, is said, and cannot answer a later no_log.
	test("a deletion planted while the log is alive is not kept and is said", async () => {
		const H = "e".repeat(64);
		const { chain, page } = longChain(1000, {
			4: { kind: "crewmate_deleted", id: "c9", audit_head: { seq: 999_999, hash: "f".repeat(64) } },
		});
		const mate = { log: "crewmate:c9", seq: 4, hash: H, seen: NOW };
		const crewPin = { log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW };
		const reply = page(crewPin);
		reply.heads.push({ log: mate.log, seq: 4, hash: H });
		reply.pins.push({ log: mate.log, seq: 4, status: "ok", proof: null });
		const first = await judgePins(reply, [crewPin, mate], async (n) => page(n));
		expect(first.contradicted).toEqual([{ id: "c9", seq: 4, hash: sha(chain[3]) }]);
		expect(first.keep).toEqual([]);
		// Later its log goes: with nothing kept, that is a change.
		const moved = applyHead(first, [crewPin, mate], NOW + 1).pins;
		const gone = page(moved.find((p) => p.log === "crew"));
		gone.pins.push({ log: mate.log, seq: 4, status: "no_log" });
		const later = await judgePins(gone, moved, async (n) => page(n), first.keep);
		expect(later.pins.find((p) => p.log === mate.log).status).toBe("changed");
	});

	// #1054: the line a proof reaches again after it was accepted (the pinned crew line is the first line of the next
	// proof) is not said twice; a line that cannot be listed counts as `more`.
	test("an accepted deletion line is not reported again, and one that cannot be listed is more", async () => {
		const H = "e".repeat(64);
		const planted = {
			kind: "crewmate_deleted",
			id: "c9",
			audit_head: { seq: 999_999, hash: "f".repeat(64) },
		};
		const { chain, page } = longChain(10, { 4: planted, 6: { ...planted, id: "bad id/../x" } });
		const mate = { log: "crewmate:c9", seq: 4, hash: H, seen: NOW };
		const odd = { log: "crewmate:bad id/../x", seq: 4, hash: H, seen: NOW };
		const crewPin = { log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW };
		const reply = page(crewPin);
		for (const m of [mate, odd]) {
			reply.heads.push({ log: m.log, seq: 4, hash: H });
			reply.pins.push({ log: m.log, seq: 4, status: "ok", proof: null });
		}
		const line = { seq: 4, hash: sha(chain[3]) };
		const first = await judgePins(reply, [crewPin, mate, odd], async (n) => page(n), [], []);
		expect(first.contradicted).toEqual([{ id: "c9", ...line }]);
		expect(first.contradictedMore).toBe(true);
		const again = await judgePins(reply, [crewPin, mate, odd], async (n) => page(n), [], [line]);
		expect(again.contradicted).toEqual([]);
	});

	// #1054: the planted line is proven in one sync only; the alert stays, against the pin this computer proved, until
	// it is accepted.
	test("a contradicted deletion stays an alert after the sync that proved it, until it is accepted", async () => {
		const pin = { log: "crewmate:c9", seq: 4, hash: "e".repeat(64), seen: NOW };
		const line = { id: "c9", seq: 9, hash: "d".repeat(64) };
		const first = contradictedChanges([], [line], false, false, [pin], NOW);
		expect(first.changes).toMatchObject([
			{
				log: "crewmate:c9",
				status: "contradicted",
				seq: 4,
				head: { seq: 4 },
				line: { seq: 9 },
				since: NOW,
				fresh: true,
			},
		]);
		// Later syncs start past the planted line: nothing found, the stored one is still reported (not fresh again).
		const later = contradictedChanges(first.kept, [], false, false, [pin], NOW + 500);
		expect(later.changes).toMatchObject([{ status: "contradicted", since: NOW, fresh: false }]);
		const storage = globalThis.localStorage;
		storage.setItem("crew:audit-contradicted:h", JSON.stringify(first.kept));
		savePins(storage, "h", [pin, { log: "crew", seq: 8, hash: "a".repeat(64), seen: NOW }]);
		// A server that cannot record it: the alert stays, the pins too.
		await expect(
			acceptAuditChain("h", later.changes, async () => {
				throw new Error("refused");
			}),
		).rejects.toThrow("refused");
		expect(JSON.parse(storage.getItem("crew:audit-contradicted:h"))).toHaveLength(1);
		// Accepting records the pin this computer proved as the old and the new head, names the line, replaces no pin.
		const calls = [];
		await acceptAuditChain("h", later.changes, async (cmd, args) => {
			calls.push([cmd, args]);
			return { refused: [] };
		});
		expect(calls).toEqual([
			[
				"crew_audit_accept",
				{
					reason: "contradicted",
					lines: [{ log: "crewmate:c9", seq: 4, hash: pin.hash, line_seq: 9, line_hash: line.hash }],
				},
			],
		]);
		expect(storage.getItem("crew:audit-contradicted:h")).toBe("[]");
		expect(loadPins(storage, "h")).toHaveLength(2);
		expect(loadPins(storage, "h").find((p) => p.log === pin.log)).toMatchObject({ seq: 4, hash: pin.hash });
		expect(JSON.parse(storage.getItem("crew:audit-accepted-lines:h"))).toEqual([line]);
	});

	// #1054 security review: accepting never moves a pin, whatever head the row carries (a log in `more` pinned its
	// progress line; the server's head is not what was proven).
	test("accepting a contradiction leaves the pin alone and a row with no pin goes by its line alone", async () => {
		const pin = { log: "crewmate:c9", seq: 4, hash: "e".repeat(64), seen: NOW };
		const row = {
			log: "crewmate:c9",
			seq: 4,
			hash: pin.hash,
			status: "contradicted",
			head: { seq: 900, hash: "c".repeat(64) },
			line: { seq: 9, hash: "d".repeat(64) },
			since: NOW,
			fresh: true,
		};
		expect(acceptHistory([pin], [row], NOW + 1)).toEqual([pin]);
		const none = contradictedChanges([], [{ id: "c8", seq: 3, hash: "b".repeat(64) }], false, false, [], NOW);
		expect(none.changes[0].head).toBeUndefined();
		const calls = [];
		await acceptAuditChain("h2", none.changes, async (cmd, args) => calls.push([cmd, args]));
		// No pin at all: the server records it only for a log it does not have.
		expect(calls).toEqual([
			[
				"crew_audit_accept",
				{
					reason: "contradicted",
					lines: [
						{ log: "crewmate:c8", seq: 0, hash: "0".repeat(64), line_seq: 3, line_hash: "b".repeat(64) },
					],
				},
			],
		]);
	});

	// #1054 security review round 3 (S1): a listed line of a crewmate that then really went away (its log gone, its pin
	// dropped) is accepted by the line alone. Held lines were stuck for good, and a full list left no room, so the crew
	// proof stopped at the next line and a later removal of another log read as `more`, not `changed`.
	test("a listed contradiction of a crewmate that is gone is accepted by its line and the proof moves again", async () => {
		const planted = { kind: "crewmate_deleted", id: "x1", audit_head: { seq: 9, hash: "f".repeat(64) } };
		const extra = Object.fromEntries(Array.from({ length: 100 }, (_, i) => [10 + i, planted]));
		// A new false line for z1 after the full list, and no deletion line for y1.
		extra[150] = { kind: "crewmate_deleted", id: "z1", audit_head: { seq: 9, hash: "f".repeat(64) } };
		const { chain, page } = longChain(200, extra);
		const crewPin = { log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW };
		const z = { log: "crewmate:z1", seq: 4, hash: "e".repeat(64), seen: NOW };
		const y = { log: "crewmate:y1", seq: 4, hash: "d".repeat(64), seen: NOW };
		const held = Array.from({ length: 100 }, (_, i) => ({
			id: "x1",
			seq: 10 + i,
			hash: sha(chain[9 + i]),
			since: NOW,
		}));
		const ask = (accepted, listed) => {
			const reply = page(crewPin);
			reply.heads.push({ log: z.log, seq: 4, hash: z.hash });
			reply.pins.push({ log: z.log, seq: 4, status: "ok", proof: null });
			// y1's log was removed with no deletion line; x1's is gone, so it has no head and no pin.
			reply.pins.push({ log: y.log, seq: 4, status: "no_log" });
			return judgePins(reply, [crewPin, z, y], async (n) => page(n), [], accepted, listed);
		};
		const stuck = await ask([], held);
		expect(stuck.contradictedCut).toBe(true);
		expect(stuck.pins.find((p) => p.log === y.log).status).toBe("more");
		// Accepting: x1 has no pin, so the rows carry no head, and the server is told by the line alone.
		const storage = globalThis.localStorage;
		storage.setItem("crew:audit-contradicted:s1", JSON.stringify(held));
		const rows = contradictedChanges(held, [], false, false, [crewPin, z, y], NOW).changes;
		expect(rows.every((c) => c.head === undefined)).toBe(true);
		const calls = [];
		await acceptAuditChain("s1", rows, async (cmd, args) => {
			calls.push(args);
			return { refused: [] };
		});
		expect(calls).toHaveLength(1);
		expect(calls[0].lines).toHaveLength(100);
		expect(calls[0].lines[0]).toMatchObject({ log: "crewmate:x1", seq: 0, hash: "0".repeat(64) });
		expect(storage.getItem("crew:audit-contradicted:s1")).toBe("[]");
		const accepted = JSON.parse(storage.getItem("crew:audit-accepted-lines:s1"));
		const moved = await ask(accepted, []);
		expect(moved.contradictedCut).toBe(false);
		expect(moved.contradicted.map((c) => c.id)).toEqual(["z1"]);
		expect(moved.pins.find((p) => p.log === y.log).status).toBe("changed");
	});

	// #1054 security review round 3 (S2): the accepted lines are written before the shortened list, so a second write that
	// fails leaves the line in the accepted ones (never in neither, where it could answer a later no_log).
	test("accepted lines are written before the contradiction list is shortened", async () => {
		const pin = { log: "crewmate:c9", seq: 4, hash: "e".repeat(64), seen: NOW };
		const line = { id: "c9", seq: 9, hash: "d".repeat(64) };
		const r = contradictedChanges([], [line], false, false, [pin], NOW);
		const storage = globalThis.localStorage;
		storage.setItem("crew:audit-contradicted:s2", JSON.stringify(r.kept));
		const full = {
			getItem: (k) => storage.getItem(k),
			removeItem: (k) => storage.removeItem(k),
			setItem: (k, v) => {
				if (String(k) === "crew:audit-contradicted:s2") throw new Error("quota");
				storage.setItem(k, v);
			},
		};
		Object.defineProperty(globalThis, "localStorage", { value: full, configurable: true });
		try {
			await acceptAuditChain("s2", r.changes, async () => ({ refused: [] }));
		} finally {
			Object.defineProperty(globalThis, "localStorage", { value: storage, configurable: true });
		}
		expect(JSON.parse(storage.getItem("crew:audit-accepted-lines:s2"))).toEqual([line]);
	});

	// #1054 security review round 4 (F3): a row accepted by its line alone is marked in the dialog, and the accepted
	// history says the deletion line's seq (the pin seq of such a row is 0).
	test("a pin-less row is marked in the dialog and the accepted history names the line", async () => {
		const withPin = {
			log: "crewmate:c9",
			seq: 4,
			hash: "e".repeat(64),
			status: "contradicted",
			head: { seq: 4, hash: "e".repeat(64) },
			line: { seq: 12, hash: "d".repeat(64) },
			since: NOW,
			fresh: true,
		};
		const noPin = { ...withPin, seq: 0, hash: "", head: undefined };
		expect(acceptRowText(noPin)).not.toBe(acceptRowText(withPin));
		expect(acceptRowText(noPin)).toContain("no pin");
		expect(acceptRowText(withPin)).not.toContain("no pin");
		const storage = globalThis.localStorage;
		storage.setItem("crew:audit-contradicted:f3", JSON.stringify([{ id: "c9", ...noPin.line, since: NOW }]));
		await acceptAuditChain("f3", [noPin], async () => ({ refused: [] }));
		expect(loadAccepted("f3")[0]).toMatchObject({ log: "crewmate:c9", seq: 12 });
	});

	// The overflow row has a label of its own (it is no crewmate's).
	test("the overflow row's hint does not talk about one crewmate", () => {
		const more = { log: "crew", seq: 0, hash: "", status: "contradicted", since: NOW, fresh: true };
		const one = { ...more, log: "crewmate:c9", line: { seq: 9, hash: "d".repeat(64) } };
		expect(changeStatusLabel(one)).toContain("this crewmate");
		expect(changeStatusLabel(more)).not.toContain("this crewmate");
	});

	// #1054 security review (N2): the list holds 100 lines and the crew log is proven only up to the line before the first
	// that does not fit, so accepting the listed ones never clears lines nobody saw: the next sync lists the rest.
	test("more contradictions than the cap are listed in turns and none is cleared unseen", async () => {
		const H = "e".repeat(64);
		const planted = {
			kind: "crewmate_deleted",
			id: "c9",
			audit_head: { seq: 999_999, hash: "f".repeat(64) },
		};
		const extra = Object.fromEntries(Array.from({ length: 103 }, (_, i) => [10 + i, planted]));
		const { chain, page } = longChain(200, extra);
		const mate = { log: "crewmate:c9", seq: 4, hash: H, seen: NOW };
		const crewPin = { log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW };
		const ask = (pins, held = [], accepted = []) => {
			const reply = page(pins.find((p) => p.log === "crew"));
			reply.heads.push({ log: mate.log, seq: 4, hash: H });
			reply.pins.push({ log: mate.log, seq: 4, status: "ok", proof: null });
			return judgePins(reply, pins, async (n) => page(n), [], accepted, held);
		};
		const first = await ask([crewPin, mate]);
		expect(first.contradicted).toHaveLength(100);
		expect(first.contradictedCut).toBe(true);
		expect(first.contradictedMore).toBe(false);
		// The crew log is proven to the 100th line (seq 109), not to its head.
		expect(first.pins[0]).toMatchObject({ status: "more", next: { seq: 109, hash: sha(chain[108]) } });
		const held = first.contradicted;
		const pins = applyHead(first, [crewPin, mate], NOW + 1).pins;
		expect(pins.find((p) => p.log === "crew")).toMatchObject({ seq: 109 });
		// Still waiting on the person: nothing new is listed, the pin does not move.
		const again = await ask(pins, held);
		expect(again.contradicted).toEqual([]);
		expect(again.contradictedCut).toBe(true);
		// Accepted: the three that did not fit are listed.
		const next = await ask(pins, [], held);
		expect(next.contradicted.map((c) => c.seq)).toEqual([110, 111, 112]);
		expect(next.contradictedCut).toBe(false);
	});

	// #1054 security review (N1): a deletion line the person accepted as false (or one still listed) is no answer when
	// the crewmate's log goes away later: the crew pin can be that very line, and nothing else says it was deleted.
	test("an accepted or listed false deletion line never answers the later disappearance of that log", async () => {
		const H = "e".repeat(64);
		const planted = {
			kind: "crewmate_deleted",
			id: "c9",
			audit_head: { seq: 999_999, hash: "f".repeat(64) },
		};
		const { chain, page } = longChain(10, { 4: planted });
		const line = { seq: 4, hash: sha(chain[3]) };
		const mate = { log: "crewmate:c9", seq: 4, hash: H, seen: NOW };
		// The crew pin is the line itself; the crewmate's log is gone.
		const crewPin = { log: "crew", seq: 4, hash: line.hash, seen: NOW };
		const gone = () => {
			const reply = page(crewPin);
			reply.pins.push({ log: mate.log, seq: 4, status: "no_log" });
			return reply;
		};
		for (const [accepted, held] of [
			[[line], []],
			[[], [line]],
		]) {
			const j = await judgePins(gone(), [crewPin, mate], async (n) => page(n), [], accepted, held);
			expect(j.pins.find((p) => p.log === mate.log).status).toBe("changed");
		}
		// Without that, the deletion is an answer (the control).
		const plain = await judgePins(gone(), [crewPin, mate], async (n) => page(n), [], [], []);
		expect(plain.pins.find((p) => p.log === mate.log).status).toBe("no_log");
	});

	// #1054 security review (N5): a person confirms a whole list in one action: one call, not one per line (the server
	// allows ten accepts a minute), and a line it refuses stays an alert while the others are accepted.
	test("a whole list is accepted in one call and a refused line stays", async () => {
		const pin = { log: "crewmate:c9", seq: 4, hash: "e".repeat(64), seen: NOW };
		const found = Array.from({ length: 100 }, (_, i) => ({ id: "c9", seq: 10 + i, hash: sha(String(i)) }));
		const r = contradictedChanges([], found, false, false, [pin], NOW);
		const storage = globalThis.localStorage;
		storage.setItem("crew:audit-contradicted:b", JSON.stringify(r.kept));
		const calls = [];
		await expect(
			acceptAuditChain("b", r.changes, async (cmd, args) => {
				calls.push([cmd, args]);
				return { refused: [{ index: 7, error: "not a deletion line of the crew log" }] };
			}),
		).rejects.toThrow("not a deletion line of the crew log");
		expect(calls).toHaveLength(1);
		expect(calls[0][1].lines).toHaveLength(100);
		const left = JSON.parse(storage.getItem("crew:audit-contradicted:b"));
		expect(left.map((c) => c.seq)).toEqual([r.kept[7].seq]);
		expect(JSON.parse(storage.getItem("crew:audit-accepted-lines:b"))).toHaveLength(99);
	});

	// The overflow row: accepting it records the listed lines and clears the ones that cannot be listed (a flag only).
	test("the overflow row clears the flag of lines that cannot be listed once the listed ones are accepted", async () => {
		const pin = { log: "crewmate:c9", seq: 4, hash: "e".repeat(64), seen: NOW };
		const r = contradictedChanges([], [{ id: "c9", seq: 10, hash: sha("x") }], true, false, [pin], NOW);
		expect(r.changes.at(-1)).toMatchObject({ log: "crew", status: "contradicted" });
		const storage = globalThis.localStorage;
		storage.setItem("crew:audit-contradicted:m", JSON.stringify(r.kept));
		storage.setItem("crew:audit-contradicted-more:m", "1");
		await acceptAuditChain("m", r.changes, async () => ({ refused: [] }));
		expect(storage.getItem("crew:audit-contradicted:m")).toBe("[]");
		expect(storage.getItem("crew:audit-contradicted-more:m")).toBeNull();
	});

	// #1054 security review (N4): every row says what it is, with the line's seq; the overflow row says what accepting does.
	test("the rows of the accept dialog name the crewmate and the line, and the overflow row is not an empty id", () => {
		const row = (seq) => ({
			log: "crewmate:c9",
			seq: 4,
			hash: "e".repeat(64),
			status: "contradicted",
			head: { seq: 4, hash: "e".repeat(64) },
			line: { seq, hash: "d".repeat(64) },
			since: NOW,
			fresh: true,
		});
		expect(acceptRowText(row(9))).toContain("c9");
		expect(acceptRowText(row(9))).toContain("9");
		expect(acceptRowText(row(9))).not.toBe(acceptRowText(row(12)));
		const more = acceptRowText({
			log: "crew",
			seq: 0,
			hash: "",
			status: "contradicted",
			since: NOW,
			fresh: true,
		});
		expect(more).toContain("cannot be listed");
		expect(
			changeText({ log: "crew", seq: 0, hash: "", status: "contradicted", since: NOW, fresh: true }, "en")
				.body,
		).not.toContain("crewmate  ");
	});

	// #1054 security review (N3): the list is written before the crew pin moves; a write that fails leaves the pins where
	// they were, so the line is proven again, never lost.
	test("a sync that cannot write the contradiction list does not move the pins", async () => {
		const H = "e".repeat(64);
		const planted = {
			kind: "crewmate_deleted",
			id: "c9",
			audit_head: { seq: 999_999, hash: "f".repeat(64) },
		};
		const { chain, page } = longChain(20, { 4: planted });
		const mate = { log: "crewmate:c9", seq: 4, hash: H, seen: NOW };
		const crewPin = { log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW };
		const storage = globalThis.localStorage;
		savePins(storage, "n3", [crewPin, mate]);
		const call = async (_cmd, args) => {
			const reply = page(args.pins?.find((p) => p.log === "crew") ?? crewPin);
			reply.heads.push({ log: mate.log, seq: 4, hash: H });
			reply.pins.push({ log: mate.log, seq: 4, status: "ok", proof: null });
			return reply;
		};
		// A storage whose write of the contradiction list fails (quota), everything else as it is.
		const full = {
			getItem: (k) => storage.getItem(k),
			removeItem: (k) => storage.removeItem(k),
			setItem: (k, v) => {
				if (String(k).startsWith("crew:audit-contradicted:")) throw new Error("quota");
				storage.setItem(k, v);
			},
		};
		Object.defineProperty(globalThis, "localStorage", { value: full, configurable: true });
		try {
			const changes = await syncAuditChain("n3", call);
			// Shown now, even though it could not be kept.
			expect(changes.some((c) => c.status === "contradicted")).toBe(true);
			expect(loadPins(storage, "n3").find((p) => p.log === "crew")).toMatchObject({ seq: 1 });
		} finally {
			Object.defineProperty(globalThis, "localStorage", { value: storage, configurable: true });
		}
		// Written: the pin moves past the line, and the list holds it.
		await syncAuditChain("n3", call);
		expect(loadPins(storage, "n3").find((p) => p.log === "crew").seq).toBe(20);
		expect(JSON.parse(storage.getItem("crew:audit-contradicted:n3"))).toHaveLength(1);
	});

	// R6-1: a kept line is dropped when its id's log shows a head again, so it cannot match a reused id.
	test("a kept deletion line is dropped when its id is seen again and cannot match the reused id", async () => {
		const stale = JSON.stringify({
			kind: "crewmate_deleted",
			id: "ghost",
			seq: 2,
			audit_head: { seq: 1, hash: "a".repeat(64) },
		});
		const { chain, page } = longChain(10);
		const crewPin = { log: "crew", seq: 1, hash: sha(chain[0]), seen: NOW };
		const reply = page(crewPin);
		reply.heads.push({ log: "crewmate:ghost", seq: 3, hash: "b".repeat(64) });
		const seen = await judgePins(reply, [crewPin], async (n) => page(n), [stale]);
		expect(seen.keep).toEqual([]);
		// The reused id's log goes without a deletion line: the old line must not answer for it.
		const ghost = { log: "crewmate:ghost", seq: 3, hash: "b".repeat(64), seen: NOW };
		const gone = page(crewPin);
		gone.pins.push({ log: ghost.log, seq: 3, status: "no_log" });
		const later = await judgePins(gone, [crewPin, ghost], async (n) => page(n), seen.keep);
		expect(later.pins[1].status).toBe("changed");
		// A line that has not been contradicted is kept, and one that matched is spent.
		const kept = await judgePins(page(crewPin), [crewPin], async (n) => page(n), [stale]);
		expect(kept.keep).toEqual([stale]);
	});

	// R5-1: a writer that outpaces the syncs leaves the log in `more` with a gap that does not shrink: a chip says so.
	test("a log that stays in more with a gap that does not shrink is called behind", async () => {
		const first = longChain(20_000);
		let pins = [{ log: "crew", seq: 1, hash: sha(first.chain[0]), seen: NOW }];
		const j1 = await judgePins(first.page(pins[0]), pins, async (n) => first.page(n));
		expect(j1.pins[0]).toMatchObject({ status: "more", gap: 20_000 - 12_769 });
		const b1 = updateBehind([], j1.pins, NOW);
		expect(b1.shown).toEqual([]);
		pins = applyHead(j1, pins, NOW).pins;
		// The writer appends another 20,000 lines before the next sync.
		const second = longChain(40_000);
		const j2 = await judgePins(second.page(pins[0]), pins, async (n) => second.page(n));
		expect(j2.pins[0].status).toBe("more");
		const b2 = updateBehind(b1.recs, j2.pins, NOW + 60);
		expect(b2.shown).toEqual([{ log: "crew", gap: j2.pins[0].gap }]);
		// R6: told once, when it first becomes behind.
		expect(b2.fresh).toEqual(b2.shown);
		expect(updateBehind(b2.recs, j2.pins, NOW + 120).fresh).toEqual([]);
		expect(j2.pins[0].gap).toBeGreaterThan(j1.pins[0].gap);
		// Caught up: it drops out.
		expect(updateBehind(b2.recs, [{ log: "crew", status: "ok" }], NOW + 120)).toEqual({
			recs: [],
			shown: [],
			fresh: [],
		});
		expect(isBehind(1, NOW, NOW + 90_000, 1)).toBe(true);
	});

	// #1169: more pins than one batch. The head of a log whose pin sits in a later batch is the one a single reply
	// proved; a head only another reply named (here the first one, which carries the head of every log) is never pinned.
	test("a pin of a later batch is never moved to a head another reply named", async () => {
		const LOGS = 70;
		const ids = Array.from({ length: LOGS }, (_, i) => `crewmate:c${String(i).padStart(2, "0")}`);
		const chains = Object.fromEntries(ids.map((id) => [id, longChain(5, { 1: { id } }).chain]));
		const headOf = (id) => ({ log: id, seq: 5, hash: sha(chains[id][4]) });
		const pins = ids.map((id) => ({ log: id, seq: 3, hash: sha(chains[id][2]), seen: NOW }));
		const target = ids[ids.length - 1];
		expect(pins.findIndex((p) => p.log === target)).toBeGreaterThanOrEqual(64);
		const forged = "f".repeat(64);
		const storage = globalThis.localStorage;
		savePins(storage, "n1169", pins);
		const asked = [];
		const call = async (_cmd, args) => {
			asked.push(args);
			// The first reply carries every log's head, and a forged one for the log decided in a later batch.
			const wanted = args.all ? ids : args.logs;
			const heads = wanted.map((id) =>
				args.all && id === target ? { ...headOf(id), hash: forged } : headOf(id),
			);
			return {
				heads,
				pins: args.pins.map((p) => ({
					log: p.log,
					seq: p.seq,
					status: "ok",
					proof: { lines: chains[p.log].slice(p.seq - 1), truncated: false },
				})),
			};
		};
		await syncAuditChain("n1169", call);
		expect(asked).toHaveLength(2);
		const stored = loadPins(storage, "n1169");
		expect(stored.some((p) => p.hash === forged)).toBe(false);
		// Every pin that moved is at the head the reply that proved it named.
		for (const p of stored) {
			expect(p.seq === 3 || (p.seq === 5 && p.hash === headOf(p.log).hash)).toBe(true);
		}
		// The logs of the first batch were proven and pinned at their heads.
		expect(stored.find((p) => p.log === ids[0])).toMatchObject({ seq: 5, hash: headOf(ids[0]).hash });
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
