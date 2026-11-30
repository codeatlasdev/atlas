// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { hasStatusCap, STATUS_COMMAND, statusActions, statusOf } from "./status.ts";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { normalizeCrewmate } from "./wire.ts";

// The real `crewmate_list` reply, written by hostd's own test (UPDATE_FIXTURES=1 cargo test -p atlas-host
// crewmate_list_json_contract): one crewmate paused, one archived, the rest active.
const real = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../mobile/test/fixtures/crewmate_list.json"), "utf8"),
);

const base = { id: "c1", name: "Nami", role: "", agent: "omp", approval: "ask", state: "idle", queued: 0 };

// The status of one crewmate comes from a crew server that may be older (no field) or newer (a value this build does
// not know) than this build (#685, tolerance pattern of #680).
describe("a crewmate's status on the wire", () => {
	test("active, paused and archived are read as sent", () => {
		for (const status of ["active", "paused", "archived"]) {
			expect(normalizeCrewmate({ ...base, status }).status).toBe(status);
		}
	});

	test("a status from a newer server is `unknown`, and the crewmate is kept with the rest of its fields", () => {
		const out = normalizeCrewmate({ ...base, status: "suspended" });
		expect(out.status).toBe("unknown");
		expect(out.name).toBe("Nami");
		expect(out.state).toBe("idle");
	});

	test("no field (an older server) stays absent on the wire object and reads as active", () => {
		const out = normalizeCrewmate(base);
		expect("status" in out).toBe(false);
		expect(statusOf(out)).toBe("active");
	});

	test("the status does not touch `state`: a paused crewmate can still be working until its task is cancelled", () => {
		const out = normalizeCrewmate({ ...base, state: "working", status: "paused" });
		expect([out.state, out.status]).toEqual(["working", "paused"]);
	});
});

describe("which actions a crewmate offers", () => {
	test("active pauses or archives, paused resumes or archives, archived only restores", () => {
		expect(statusActions("active", true)).toEqual(["pause", "archive"]);
		expect(statusActions("paused", true)).toEqual(["resume", "archive"]);
		expect(statusActions("archived", true)).toEqual(["restore"]);
	});

	test("an unknown status offers nothing, and neither does a server without the capability", () => {
		expect(statusActions("unknown", true)).toEqual([]);
		for (const s of ["active", "paused", "archived", "unknown"]) expect(statusActions(s, false)).toEqual([]);
	});

	test("resume and restore send the same command; every action has one", () => {
		expect(STATUS_COMMAND.restore).toBe(STATUS_COMMAND.resume);
		expect(STATUS_COMMAND).toEqual({
			pause: "crewmate_pause",
			resume: "crewmate_resume",
			restore: "crewmate_resume",
			archive: "crewmate_archive",
		});
	});
});

describe("hasStatusCap reads `info.caps`", () => {
	test("true only when the list holds crewmate_status", () => {
		expect(hasStatusCap(["pty_attach_raw", "crewmate_status"])).toBe(true);
		expect(hasStatusCap(["pty_attach_raw"])).toBe(false);
		expect(hasStatusCap(undefined)).toBe(false);
		expect(hasStatusCap("crewmate_status")).toBe(false);
	});
});

describe("the real crewmate_list reply", () => {
	test("each crewmate's status is read as hostd serialized it, apart from the crew-wide `paused`", () => {
		const status = Object.fromEntries(real.crewmates.map((c) => [c.id, normalizeCrewmate(c).status]));
		expect(status).toEqual({
			"crewmate-working": "active",
			"crewmate-done": "active",
			"crewmate-opencode": "paused",
			"crewmate-archived": "archived",
		});
		expect(real.paused).toBe(false);
	});
});
