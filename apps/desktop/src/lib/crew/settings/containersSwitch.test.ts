// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The Containers row of a crewmate's General page (#980): a kit Switch that sends `crewmate_limits_set {containers}`
// to the crew server of the open crewmate, exactly as the checkbox it replaced did.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		return a.cmd === "crewmate_list" ? { crewmates: [], paused: false } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Switch");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: BehaviourCard } = await import("./BehaviourCard.svelte");
const { CrewmateSettings } = await import("./settings.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

let done: (() => void) | undefined;
beforeEach(() => (calls.length = 0));
afterEach(() => {
	done?.();
	done = undefined;
});
const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
async function render(limits) {
	const crewmate = {
		id: "c1",
		name: "Ana",
		agent: "claude",
		approval: "ask",
		mode: "ask",
		state: "idle",
		queued: 0,
		limits,
	};
	crew.servers = [{ key: "ssh:me@box", name: "box", crewmates: [crewmate], ok: true }];
	crew.selected = { hostKey: "ssh:me@box", crewmateId: "c1", hostName: "box" };
	const settings = new CrewmateSettings();
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(BehaviourCard, { target, props: { crewmate, settings } }));
	done = () => (unmount(app), target.remove());
	await settle();
	return target;
}
const row = (t) => t.querySelector('[role="switch"][aria-label="Containers"]');

describe("the Containers switch", () => {
	test("shows the crewmate's setting", async () => {
		expect(row(await render({ containers: true })).getAttribute("aria-checked")).toBe("true");
	});

	test("is off when the crewmate has no limits", async () => {
		expect(row(await render(undefined)).getAttribute("aria-checked")).toBe("false");
	});

	test("turning it on asks the crew server of that crewmate to give it containers", async () => {
		const t = await render({ containers: false });
		row(t).click();
		await settle();
		expect(calls.find((c) => c.cmd === "crewmate_limits_set")).toEqual({
			cmd: "crewmate_limits_set",
			args: { host: "ssh:me@box", id: "c1", containers: true },
		});
	});
});
