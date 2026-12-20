// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_host: string, { cmd, args }: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd, args });
		if (cmd === "crew_policy_get") {
			return { rules: [{ id: "keep-me" }], notify: { window_min: 3 } };
		}
		return {};
	},
}));
const { askable, escalationOf, parsePeople, parsePolicy, saveEscalation, withEscalation } =
	await import("./escalation.ts");

describe("escalation of the crew policy", () => {
	test("reading and writing it leaves the rest of notify and the rules as they were", () => {
		const policy = parsePolicy({
			rules: [{ id: "r" }],
			notify: { window_min: 2, quiet_hours: { from: "22:00", to: "07:00" } },
		});
		const on = withEscalation(policy.notify, { after_min: 15, order: ["m-1"] });
		expect(on).toEqual({
			window_min: 2,
			quiet_hours: { from: "22:00", to: "07:00" },
			escalation: { after_min: 15, order: ["m-1"] },
		});
		expect(escalationOf(on)).toEqual({ after_min: 15, order: ["m-1"] });
		expect(withEscalation(on, null)).toEqual(policy.notify);
		expect(policy.rules).toEqual([{ id: "r" }]);
	});

	test("a policy without the section, or with one this desktop cannot read, is no escalation", () => {
		expect(escalationOf(parsePolicy({}).notify)).toBeNull();
		expect(escalationOf({ escalation: "soon" })).toBeNull();
		expect(parsePolicy(null)).toEqual({ rules: [], notify: {} });
	});

	test("only people who can answer can be asked: not a viewer, not the owner (always last)", () => {
		const people = parsePeople({
			members: [
				{ id: "owner", name: "Owner", role: "owner" },
				{ id: "m-1", name: "Ana", role: "operator" },
				{ id: "m-2", name: "Vic", role: "viewer" },
			],
		});
		expect(askable(people).map((p) => p.id)).toEqual(["m-1"]);
		expect(parsePeople({})).toEqual([]);
	});

	test("saving reads the file again and writes its rules and the rest of notify back", async () => {
		calls.length = 0;
		await saveEscalation("ssh:srv", { after_min: 10, order: ["m-1"] });
		const set = calls.find((c) => c.cmd === "crew_policy_set");
		expect(set.args).toEqual({
			host: "ssh:srv",
			scope: "crew",
			rules: [{ id: "keep-me" }],
			notify: { window_min: 3, escalation: { after_min: 10, order: ["m-1"] } },
		});
		await saveEscalation("ssh:srv", null);
		const off = calls.filter((c) => c.cmd === "crew_policy_set").at(-1);
		expect(off.args.notify).toEqual({ window_min: 3 });
	});
});
