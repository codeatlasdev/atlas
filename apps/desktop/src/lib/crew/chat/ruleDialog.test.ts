// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// "Open the rule" lands on the rule (#1229, #1233). Only the Tauri boundary is scripted, with hostd's `crew_policy_get`.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
const rule = { id: "no-push", label: "No pushes", effect: "deny" };
const other = { id: "no-rm", effect: "deny" };
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd !== "crew_policy_get") return {};
		return a.args.scope === "crew" ? { rules: [other, rule] } : { rules: [], team: null };
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
// Loaded after the mocks above are registered: a static import would bind the real Tauri modules first.
const { findRule, saveRule } = await import("./rulePolicy.ts");

describe("the rule that refused a task", () => {
	test("is found where it is stored and removed without touching the others", async () => {
		const found = await findRule("", "c1", "no-push");
		expect(found).toMatchObject({ scope: "crew", index: 1 });
		calls.length = 0;
		await saveRule("", found, null);
		expect(calls).toEqual([{ cmd: "crew_policy_set", args: { scope: "crew", rules: [other] } }]);
	});

	test("a shipped or repository rule is in none of the files", async () => {
		expect(await findRule("", "c1", "default.force-push")).toBeNull();
	});
});
