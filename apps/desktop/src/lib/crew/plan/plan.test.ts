// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// Plan usage (#1267), read from what a real hostd answered (`testdata/crew/crew_plan_usage.json`, written by
// `crew_plan_usage_reads_each_account_and_never_makes_a_number_up` from the recorded answer of claude 2.1.340). Only the
// Tauri boundary is stubbed.
const fx = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/crew_plan_usage.json"), "utf8"),
);

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let reply = fx;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd?: string; args?: Record<string, unknown> } = {}) => {
		if (cmd !== "host_call") return {};
		calls.push({ cmd: a.cmd, args: a.args ?? {} });
		return a.cmd === "crew_plan_usage" ? structuredClone(reply) : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Progress");

const { flushSync, mount, tick, unmount } = await import("svelte");
const plan = await import("./plan.ts");
const { planHigh, plans } = await import("./plan.svelte.ts");
const { default: PlanWindows } = await import("./PlanWindows.svelte");

const work = () => plan.parsePlan(fx).readings.find((r) => r.account === "acc-000000000000");

let done = () => {};
afterEach(() => {
	done();
	done = () => {};
	plans.by = {};
	reply = fx;
});

async function show(reading) {
	const target = document.body.appendChild(document.createElement("div"));
	const app = mount(PlanWindows, { target, props: { reading } });
	flushSync();
	await tick();
	done = () => {
		unmount(app);
		target.remove();
	};
	return target;
}

describe("plan usage", () => {
	test("each window has its meter and its number", async () => {
		const el = await show(work());
		const bars = [...el.querySelectorAll('[role="progressbar"]')];
		expect(bars.map((b) => b.getAttribute("aria-valuenow"))).toEqual(["56", "85"]);
		expect(el.textContent).toContain("85% used");
		expect(el.textContent).toContain("resets");
	});

	test("a reading with nothing to show says so, with the reason, and no number", async () => {
		const gone = plan.parsePlan({
			readings: [{ ...work(), state: "not_available", reason: "signed_out" }],
		}).readings[0];
		const el = await show(gone);
		expect(el.querySelector('[role="progressbar"]')).toBeNull();
		expect(el.textContent).toContain("Not available: Signed out");
		expect(el.textContent).not.toContain("%");
	});

	test("an old reading says how old it is", async () => {
		const old = {
			...work(),
			state: "stale",
			reason: "failed",
			read_at: Math.floor(Date.now() / 1000) - 2400,
		};
		const el = await show(old);
		expect(el.textContent).toContain("40 minutes ago");
		expect(el.textContent).toContain("The engine did not answer");
	});

	test("a crewmate is warned only at 90% of the account it runs on", async () => {
		calls.length = 0;
		await plan.loadPlan("ssh:me@box");
		await plan.setPlanHold("ssh:me@box", 80);
		expect(calls).toEqual([
			{ cmd: "crew_plan_usage", args: { host: "ssh:me@box", refresh: false } },
			{ cmd: "crew_settings_set", args: { host: "ssh:me@box", plan_hold_pct: 80 } },
		]);
		expect(planHigh("ssh:me@box", "cm-ana")).toBe(0);
		reply = structuredClone(fx);
		reply.readings.find((r) => r.crewmates.includes("cm-ana")).windows[1].used_pct = 92;
		await plan.loadPlan("ssh:me@box");
		expect(planHigh("ssh:me@box", "cm-ana")).toBe(92);
		expect(planHigh("ssh:me@box", "someone-else")).toBe(0);
	});
});
