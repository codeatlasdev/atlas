// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// A crewmate's permission mode in its settings (#1321): the kit's select shows the choice at once, asks before Full bypass,
// and when the person declines it shows the mode hostd still has, with nothing sent.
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
await uiKit.useRealKit("Select", "Switch");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: BehaviourCard } = await import("./BehaviourCard.svelte");
const { CrewmateSettings } = await import("./settings.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");

let done: (() => void) | undefined;
beforeEach(() => (calls.length = 0));
afterEach(async () => {
	done?.();
	done = undefined;
	// Nothing selected, nothing left to read: the store must not fetch for this crewmate after the file is over.
	crew.selected = null;
	crew.servers = [];
	ask.current = null;
	await settle();
	document.body.innerHTML = "";
});
const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
async function render() {
	const crewmate = {
		id: "c1",
		name: "Ana",
		agent: "claude",
		approval: "ask",
		mode: "ask",
		state: "idle",
		queued: 0,
	};
	crew.servers = [
		{
			key: "ssh:me@box",
			name: "box",
			crewmates: [crewmate],
			ok: true,
			policy: { default_approval: "ask", allow_bypass: true, allow_full_bypass: true },
		},
	];
	crew.selected = { hostKey: "ssh:me@box", crewmateId: "c1", hostName: "box" };
	const settings = new CrewmateSettings();
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(BehaviourCard, { target, props: { crewmate, settings } }));
	done = () => unmount(app);
	await settle();
	return target;
}
const trigger = (t) =>
	[...t.querySelectorAll(".ca-sel")]
		.find((w) => w.querySelector("span[hidden]")?.textContent === "Permission mode")
		?.querySelector("button");

test("declining Full bypass shows the mode the crewmate has, and sends nothing", async () => {
	const t = await render();
	expect(trigger(t).textContent).toContain("Ask");
	trigger(t).click();
	await settle();
	[...document.querySelectorAll('[role="option"]')]
		.find((o) => o.textContent.trim() === "Full bypass")
		.click();
	await settle();

	expect(ask.current, "the person is asked first").not.toBeNull();
	ask.current.resolve(false);
	await settle();

	expect(trigger(t).textContent).toContain("Ask");
	expect(calls.some((c) => c.cmd === "crewmate_set_approval")).toBe(false);
	expect(t.querySelector('[role="alert"]')).toBeNull();
});
