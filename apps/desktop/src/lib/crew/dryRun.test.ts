// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";

// Dry runs (R11, #708) against what the Rust serializer wrote: `crew_dry_run.json` is a real hostd's `crew_dry_run` reply (a
// recorded task rehearsed under a rule that denies pushes) and its `crew_replays` reply (crates/atlas-host/src/crew/tests/dry_run.rs,
// UPDATE_FIXTURES=1). Only the Tauri boundary is stubbed, and it records what the app sends.
const wire = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../mobile/test/fixtures/crew_dry_run.json"), "utf8"),
);

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		return a.cmd === "crew_dry_run" ? wire.report : a.cmd === "crew_replays" ? wire.replays : {};
	},
}));

const { hasDryRun, lines, listReplays, parsePolicyText, parseReport, preview } = await import("./dryRun.ts");

beforeEach(() => {
	calls.length = 0;
});

describe("a report of the real crew server", () => {
	test("reads every step and says which decision the change moved", () => {
		const r = parseReport(wire.report);
		expect(r.summary.changed).toBe(1);
		const push = r.steps.find((s) => s.input === "git push origin HEAD");
		expect(push.decision).toMatchObject({
			decision: "deny",
			source: "policy",
			rule: "org.no-push",
			scope: "crew",
		});
		expect(push.changed).toBe(true);
		expect(push.before).toMatchObject({ decision: "allow" });
	});

	test("the changed step comes first, in words, and the call after a stop is marked", () => {
		const l = lines(parseReport(wire.report));
		expect(l[0].changed).toBe(true);
		expect(l[0].text).toContain("git push origin HEAD");
		expect(l[0].text).toContain("→");
		expect(l.filter((x) => x.afterStop).length).toBe(parseReport(wire.report).summary.after_stop);
		expect(l.filter((x) => x.changed).length).toBe(1);
	});

	test("a field or a step a newer crew server adds is ignored, a missing one is empty", () => {
		const r = parseReport({
			...wire.report,
			hologram: true,
			steps: [{ kind: "call", tool: "Bash", warp: 1 }, 7],
		});
		expect(r.steps.map((s) => s.kind)).toEqual(["call", ""]);
		expect(parseReport(null).steps).toEqual([]);
	});
});

describe("the commands", () => {
	test("the capability is read from info.caps", () => {
		expect(hasDryRun({ caps: ["crew", "crew_dry_run"] })).toBe(true);
		expect(hasDryRun({ caps: ["crew"] })).toBe(false);
		expect(hasDryRun(null)).toBe(false);
	});

	test("a preview sends the recording and the change, to the right server, and applies nothing", async () => {
		const edit = { scope: "crew", rules: [] };
		const r = await preview("host-1", "c1", "task:t1:1", [edit]);
		expect(calls).toEqual([
			{
				cmd: "crew_dry_run",
				args: { host: "host-1", crewmate: "c1", replay_ref: "task:t1:1", policy: [edit] },
			},
		]);
		expect(r.summary.changed).toBe(1);
	});

	test("the recordings are listed newest first, with whether recording is on", async () => {
		const r = await listReplays("", "c1");
		expect(calls[0]).toEqual({ cmd: "crew_replays", args: { crewmate: "c1" } });
		expect(r.replays.map((x) => x.ref)).toEqual(wire.replays.replays.map((x) => x.ref));
	});
});

describe("the policy text", () => {
	test("an object or a list of objects is a change, anything else is not", () => {
		expect(parsePolicyText('{"scope":"crew"}')).toEqual([{ scope: "crew" }]);
		expect(parsePolicyText('[{"scope":"crew"},{"scope":"project","id":"p"}]')).toHaveLength(2);
		expect(parsePolicyText("  ")).toEqual([]);
		for (const bad of ["{", "7", "[1]", '"x"', "null"]) expect(parsePolicyText(bad)).toBeNull();
	});
});
