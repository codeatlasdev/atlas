// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../../test/tauri.ts";

// What the Resources, Voice and Devices sections of a crew server's page say, on the real sections: only the IPC is
// fake. Found in the real app (#1331 review): the isolation sentence leaked hostd's English with parentheses inside
// parentheses, "0 B" said nothing, the heavy-jobs box was empty with a Save that was always on, Voice showed its state
// twice and Devices repeated its own title.
const HOST = "ssh:atlas-crew@north";
let resources: Record<string, unknown>;
let budget: Record<string, unknown>;
let voice: Record<string, unknown>;
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd?: string; args?: Record<string, unknown> } = {}) => {
		if (cmd !== "host_call") return {};
		const args = a.args ?? {};
		calls.push({ cmd: a.cmd, args });
		switch (a.cmd) {
			case "info":
				return { version: "1.5.0-alpha.31", caps: ["crew_resources"] };
			case "crew_resources_get":
				return resources;
			case "crew_resources_set":
				return {
					...resources,
					defaults: { agent_heavy_hold_minutes: args.agent_heavy_hold_minutes },
					heavy_hold_minutes: { value: args.agent_heavy_hold_minutes, source: "server" },
				};
			case "crew_settings_get":
				return { short_replies: false, memory_budget: budget };
			case "mobile_devices":
				return { devices: [] };
			case "crew_voice_status":
				return voice;
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
const uiKit = await import("../../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Switch", "EmptyState", "Skeleton", "Spinner", "TextField");

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Resources } = await import("./Resources.svelte");
const { default: Voice } = await import("./Voice.svelte");
const { default: DevicesBlock } = await import("../DevicesBlock.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { voiceStatus } = await import("#lib/crew/voice/status.svelte.ts");

const noIsolation = "crewmates do not run as their own users here (no spawn helper)";
let done: (() => void) | undefined;
beforeEach(() => {
	crew.servers = [{ key: HOST, name: "atlas-crew@north", ok: true, conn: "ok", crewmates: [] }];
	resources = {
		defaults: {},
		applies: {
			cpu: { available: false, reason: noIsolation },
			io: { available: false, reason: noIsolation },
			heavy: { available: true },
		},
		heavy_hold_minutes: { value: 60, source: "built_in" },
	};
	budget = { caps_sum: 0, mem_total: 8 * 1024 ** 3, over: false };
	voice = { enabled: false, engine: null, max_seconds: 300 };
	voiceStatus.loaded = {};
});
afterEach(() => {
	// A read of a server that failed schedules its own retry on the store: it must not outlive the file.
	crew.dispose();
	done?.();
	done = undefined;
	calls.length = 0;
	document.body.innerHTML = "";
});
const settle = async () => {
	for (let i = 0; i < 8; i++) await tick();
	flushSync();
	await new Promise((r) => setTimeout(r, 20));
	flushSync();
};
async function render(Component, props = { hostKey: HOST }) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Component, { target, props }));
	done = () => unmount(app);
	await settle();
	return target;
}
const row = (t, id) => t.querySelector(`[data-setting="${id}"]`);
const text = (el) => el.textContent.replace(/\s+/g, " ").trim();

test("a server without per-crewmate users says why in plain words, with no hostd text in parentheses", async () => {
	const t = await render(Resources);
	for (const id of ["crew-resources-cpu", "crew-resources-io"]) {
		const said = text(row(t, id));
		expect(said).toContain("runs every crewmate under one user");
		expect(said).toContain("atlas crew install");
		expect(said).not.toContain("spawn helper");
		expect(said).not.toContain("(");
	}
});

test("another reason is kept, as a detail and not as a parenthesis", async () => {
	resources.applies.cpu = { available: false, reason: "the spawn helper did not answer: timed out" };
	const t = await render(Resources);
	const said = text(row(t, "crew-resources-cpu"));
	expect(said).toContain("Detail: the spawn helper did not answer: timed out");
	expect(said).not.toContain("(");
});

test("no memory cap says so instead of 0 B; a sum is shown against the server's memory", async () => {
	let t = await render(Resources);
	expect(text(row(t, "crew-memory-budget"))).toContain(
		"No crewmate has a memory cap. The server has 8.0 GB.",
	);
	expect(text(row(t, "crew-memory-budget"))).not.toContain("0 B");
	done();
	budget = { caps_sum: 2 * 1024 ** 3, mem_total: 8 * 1024 ** 3, over: false };
	t = await render(Resources);
	expect(text(row(t, "crew-memory-budget"))).toContain("2.0 GB of 8.0 GB");
});

test("heavy jobs shows the value in force as the placeholder, and Save waits for a change", async () => {
	const t = await render(Resources);
	const box = row(t, "crew-resources-heavy").querySelector("input");
	expect(box.value).toBe("");
	expect(box.placeholder).toBe("60");
	const save = [...row(t, "crew-resources-heavy").querySelectorAll("button")].find(
		(b) => b.textContent.trim() === "Save",
	);
	expect(save.disabled).toBe(true);
	box.value = "30";
	box.dispatchEvent(new Event("input", { bubbles: true }));
	await settle();
	expect(save.disabled).toBe(false);
	save.click();
	await settle();
	expect(calls.find((c) => c.cmd === "crew_resources_set").args.agent_heavy_hold_minutes).toBe(30);
	// Saved: the box shows what is set and there is nothing left to save.
	expect(box.value).toBe("30");
	expect(save.disabled).toBe(true);
});

test("voice shows one control: the state row is there only when it says more than the switch", async () => {
	let t = await render(Voice);
	expect(row(t, "crew-voice-switch")).not.toBeNull();
	expect(row(t, "crew-voice")).toBeNull();
	expect(t.querySelectorAll('[role="switch"], input[type="checkbox"]')).toHaveLength(1);
	done();
	voiceStatus.loaded = {};
	voice = {
		enabled: true,
		engine: { kind: "whisper_cpp", label: "Whisper small", model: "small", ready: true, detail: null },
		max_seconds: 300,
	};
	t = await render(Voice);
	expect(text(row(t, "crew-voice"))).toContain("Whisper small");
	expect(row(t, "crew-voice-switch")).not.toBeNull();
});

test("devices do not repeat the section's own title", async () => {
	const t = await render(DevicesBlock, { hostKey: HOST, name: "north" });
	expect([...t.querySelectorAll("h3")].map((h) => h.textContent.trim())).not.toContain("Devices");
	expect(row(t, "crew-devices")).not.toBeNull();
});
