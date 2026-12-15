// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import secrets from "../../../../../../testdata/crew/crew_secrets.json" with { type: "json" };

// A crewmate's Secrets and Memory pages when the crew server cannot be read (a dropped connection, not an old server):
// the page says why instead of "older than secret leases" or an empty notebook that a blur would save over the real one.
let reply: (cmd: string) => unknown = () => ({});
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string }) => {
		const r = await reply(a.cmd);
		if (r instanceof Error) throw r.message;
		return r;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: SecretsSection } = await import("./SecretsSection.svelte");
const { default: MemorySection } = await import("./MemorySection.svelte");
const { CrewmateSettings } = await import("./settings.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

let done: (() => void) | undefined;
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
const crewmate = { id: "c1", name: "Ana" };
function show(component, props) {
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "This computer" };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	done = () => (unmount(app), target.remove());
	return target;
}

describe("a page whose read failed", () => {
	test("Secrets names the failure, not an older server", async () => {
		reply = () => new Error("connection reset by the crew server");
		const t = show(SecretsSection, { crewmate });
		await settle();
		expect(t.textContent).toContain("Could not read the secrets: connection reset by the crew server");
		expect(t.textContent).not.toContain("older than secret leases");
	});

	test("Secrets still says an old server is old", async () => {
		reply = () => new Error("unknown command: crewmate_secrets");
		const t = show(SecretsSection, { crewmate });
		await settle();
		expect(t.textContent).toContain("older than secret leases");
	});

	test("Secrets lists them when the read worked", async () => {
		reply = () => secrets.crewmate_secrets;
		const t = show(SecretsSection, { crewmate });
		await settle();
		expect(t.textContent).toContain("STRIPE_KEY");
	});

	test("Memory shows the failure and no notebook to type over the real one", async () => {
		reply = () => new Error("connection reset by the crew server");
		const settings = new CrewmateSettings();
		crew.selected = { hostKey: "", crewmateId: "c1", hostName: "This computer" };
		await settings.loadMemory();
		const t = show(MemorySection, { crewmate, settings });
		await settle();
		expect(t.textContent).toContain("Could not read the memory: connection reset by the crew server");
		expect(t.querySelector("textarea")).toBeNull();
	});
});

describe("the Usage page", () => {
	test("shows skeletons while loading, then why a read failed, never zero totals", async () => {
		const { default: Usage } = await import("./UsageSection.svelte");
		let release;
		const gate = new Promise((r) => (release = r));
		reply = (cmd) =>
			cmd === "crewmate_usage" ? gate.then(() => new Error("connection reset by the crew server")) : {};
		const settings = new CrewmateSettings();
		crew.selected = { hostKey: "", crewmateId: "c1", hostName: "This computer" };
		const loading = settings.loadUsage();
		const t = show(Usage, { crewmate, settings });
		await settle();
		// Skeletons of the chart and the totals (named for a screen reader), not the bare word, and never zero totals.
		expect(t.querySelector('[aria-busy="true"]')?.getAttribute("aria-label")).toBe("Loading…");
		expect(t.textContent).not.toContain("Today: 0");
		release();
		await loading;
		await settle();
		expect(t.textContent).toContain("Could not read the usage: connection reset by the crew server");
		expect(t.textContent).not.toContain("Today");
	});
});
