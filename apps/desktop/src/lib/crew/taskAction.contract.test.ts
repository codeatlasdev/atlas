// @ts-nocheck
// Cross-boundary contract (AGENTS.md): the action cards in CrewmateView read these exact keys per kind. The fixture is the
// real Rust `TaskAction` serialized by crates/atlas-host/src/crewmates/tests.rs (task_action_fixture_is_real_payload),
// the same file the phone's contract test reads, so a rename on the Rust side turns this red.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const actions = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../testdata/crew/task_actions.json"), "utf8"),
);

/** Keys CrewmateView reads for each kind (CrewmateTask.action in lib/crew.ts). */
const READS: Record<string, string[]> = {
	connect_github: ["reason"],
	provide_secret: ["name", "label", "reason"],
	input: ["label", "reason", "placeholder"],
	choose: ["question", "options"],
	sign_in_engine: ["engine"],
	refused: ["reasons"],
	prove_ui: ["reason"],
	uncertain_call: ["reason", "calls"],
	unattended_engine: ["engine", "origin", "code", "reason"],
	dropped: ["trigger_id", "cap", "dropped"],
	budget: ["limit", "used", "max", "day", "code", "reason"],
	delegation: ["from_crewmate", "from_name", "from_task", "objective", "code", "reason"],
	approval: ["req", "tool", "action_hash", "expires_at", "code", "reason"],
};

describe("TaskAction wire shape", () => {
	test("every kind the desktop renders is produced by hostd", () => {
		expect(actions.map((a) => a.kind).sort()).toEqual(Object.keys(READS).sort());
	});

	for (const [kind, keys] of Object.entries(READS)) {
		test(`${kind} carries the keys its card reads`, () => {
			const a = actions.find((x) => x.kind === kind);
			for (const k of keys) expect(a).toHaveProperty(k);
		});
	}

	test("refused carries its reasons as plain strings (rendered as a list)", () => {
		const r = actions.find((x) => x.kind === "refused");
		expect(r.reasons.length).toBeGreaterThan(0);
		expect(r.reasons.every((o) => typeof o === "string")).toBe(true);
	});

	test("uncertain_call lists its calls with the id, tool and command the card shows", () => {
		const u = actions.find((x) => x.kind === "uncertain_call");
		expect(u.reason).toBe("outcome_unknown");
		expect(u.calls.length).toBeGreaterThan(0);
		for (const c of u.calls)
			for (const k of ["call_id", "tool", "summary"]) expect(typeof c[k]).toBe("string");
	});

	test("choose options are plain strings (rendered as A, B, C…)", () => {
		const c = actions.find((x) => x.kind === "choose");
		expect(c.options.every((o) => typeof o === "string")).toBe(true);
	});
});
