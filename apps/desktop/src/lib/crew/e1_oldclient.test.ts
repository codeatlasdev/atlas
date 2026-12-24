// @ts-nocheck E1: alpha.28's own normalizers over the real JSON of a crew server built from main (1.5.0-alpha.29 work).
import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { normalizeCrewmate, normalizeTask } from "./wire.ts";

const DIR = process.env.E1_DIR!;
const list = JSON.parse(readFileSync(`${DIR}/crewmate_list.json`, "utf8"));

test("the previous alpha lists every crewmate of the new server", () => {
	const out = list.crewmates.map((c) => normalizeCrewmate(c));
	expect(out.length).toBe(list.crewmates.length);
	for (const c of out) {
		expect(["idle", "working", "needs_you", "unknown"]).toContain(c.state);
		expect(typeof c.name).toBe("string");
	}
	console.log("crewmates:", out.map((c) => `${c.name}:${c.state}${c.status ? "/" + c.status : ""}`).join(", "));
});

test("the previous alpha lists the tasks of every crewmate, unknown cards included", () => {
	let n = 0;
	const kinds = new Set<string>();
	for (const f of readdirSync(DIR).filter((f) => f.startsWith("tasks-"))) {
		const { tasks } = JSON.parse(readFileSync(`${DIR}/${f}`, "utf8"));
		for (const raw of tasks) {
			const t = normalizeTask(raw);
			n++;
			expect(t.ts).toBe(raw.ts * 1000);
			expect(["queued", "running", "done", "failed", "cancelled", "waiting_action", "unknown"]).toContain(t.state);
			if (t.action) kinds.add(`${raw.action.kind} -> ${t.action.kind}`);
		}
	}
	console.log("tasks:", n, "| card kinds (wire -> shown):", [...kinds].join("; "));
	expect(n).toBeGreaterThan(0);
});
