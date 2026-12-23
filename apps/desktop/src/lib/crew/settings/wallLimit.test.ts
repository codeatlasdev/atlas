// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The time limit editor (#1229) against the real component. Only the Tauri boundary is scripted, with hostd's
// `crew_policy_get` shape: a crew file that limits everybody to 30 minutes and a crewmate file of its own.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd !== "crew_policy_get") return {};
		return a.args.scope === "crew"
			? { budget: { wall_minutes_per_task: 30, tasks_per_day: 20 } }
			: { budget: { wall_minutes_per_task: 45 }, team: null };
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "NumberField");
// Loaded after the mocks above are registered: a static import would bind the real Tauri modules first.
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: WallLimit } = await import("./WallLimit.svelte");
const { writesFor } = await import("./wallLimit.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	calls.length = 0;
});
const settle = async () => {
	for (let i = 0; i < 10; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
const click = async (root, label) => {
	[...root.querySelectorAll("button")].find((b) => b.textContent.trim() === label).click();
	await settle();
};

describe("the time limit per task", () => {
	test("raising past the crew's limit writes both files, keeps the other limits and says so", async () => {
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() =>
			mount(WallLimit, { target, props: { hostKey: "", crewmateId: "c1", minutes: 30 } }),
		);
		done = () => (unmount(app), target.remove());
		await click(target, "Change limit");
		const input = target.querySelector("input");
		input.value = "60";
		input.dispatchEvent(new Event("input", { bubbles: true }));
		input.dispatchEvent(new Event("change", { bubbles: true }));
		await settle();
		expect(target.textContent).toContain("This also changes the limit for every crewmate.");
		await click(target, "Save");
		expect(calls.filter((c) => c.cmd === "crew_policy_set").map((c) => c.args)).toEqual([
			{ scope: "crew", budget: { wall_minutes_per_task: 60, tasks_per_day: 20 } },
			{ scope: "crewmate", id: "c1", budget: { wall_minutes_per_task: 60 } },
		]);
	});

	test("raising under another file's limit, or lowering, leaves the crew's alone", () => {
		const sections = [
			{ scope: "crew", budget: { wall_minutes_per_task: 120 } },
			{ scope: "crewmate", id: "c1", budget: { wall_minutes_per_task: 30 } },
		];
		expect(writesFor(sections, 60).map((s) => s.scope)).toEqual(["crewmate"]);
		expect(writesFor(sections, 10).map((s) => s.scope)).toEqual(["crewmate"]);
		expect(writesFor([{ scope: "crewmate", budget: {} }], 10).map((s) => s.scope)).toEqual(["crewmate"]);
	});
});
