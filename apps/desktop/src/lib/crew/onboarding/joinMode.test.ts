// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The Add a crew server screen while "Join with a code or link" is chosen must stop telling the SSH install story:
// its own subtitle, its own illustration (no `atlas crew install`, no authorized_keys, no install steps) and a progress
// bar that does not count an engine step a join never has. Real `CrewOnboarding`; only the Tauri boundary is fake.
window.__TAURI_INTERNALS__ = { invoke: async () => null, transformCallback: () => 0 };
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => {
		if (cmd === "crew_servers_list" || cmd === "ssh_hosts_list") return [];
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Checkbox", "CopyButton", "Button", "TextField", "ToggleGroup/SegmentedControl");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewOnboarding } = await import("./CrewOnboarding.svelte");
const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

const settle = async () => {
	for (let i = 0; i < 10; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

async function connectScreen() {
	// The first run: no crew server yet (the store is shared by every test file of the process).
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true, conn: "ok" }];
	window.__atlas = {};
	crewOnboarding.start = "connect";
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(CrewOnboarding, { target, props: { ondone: () => {} } }));
	done = () => (unmount(app), target.remove());
	await settle();
	// The overlay moves itself to <body>.
	return { ob: window.__atlas.crewOb, el: document.querySelector('[data-testid="crew-onboarding"]') };
}

const bar = (el) => Number(el.querySelector('[role="progressbar"]').getAttribute("aria-valuenow"));

test("the SSH way keeps the install subtitle, scene and progress", async () => {
	const { el } = await connectScreen();
	expect(el.textContent).toContain("A Linux server you can SSH into");
	expect(el.querySelector('[data-testid="connect-scene"]')).not.toBeNull();
	expect(el.querySelector('[data-testid="join-art"]')).toBeNull();
	expect(el.textContent).toContain("authorized_keys");
	expect(bar(el)).toBe(60);
});

test("joining has its own subtitle and illustration, and nothing of the SSH install is on screen", async () => {
	const { ob, el } = await connectScreen();
	ob.mode = "join";
	await settle();
	expect(el.textContent).toContain("nothing is installed on the server");
	expect(el.textContent).not.toContain("SSH into");
	expect(el.textContent).not.toContain("systemd");
	expect(el.querySelector('[data-testid="join-art"]')).not.toBeNull();
	expect(el.querySelector('[data-testid="connect-scene"]')).toBeNull();
	for (const install of [
		"authorized_keys",
		"atlas crew install",
		"Ready when you are",
		"Nothing on the server changes until",
	]) {
		expect(el.textContent).not.toContain(install);
	}
	// A join ends at this step: the bar is not the five-step install flow.
	expect(bar(el)).toBe(75);
	// And back to SSH puts the install story back.
	ob.mode = "ssh";
	await settle();
	expect(el.querySelector('[data-testid="connect-scene"]')).not.toBeNull();
	expect(bar(el)).toBe(60);
});
