// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// The owner (alpha.35): "Help" replayed the old onboarding. It is help about the screen in front of the person, with the
// way back to what they left unfinished.
const opened = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => (cmd === "open_url" && opened.push(args.url), null),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("Kbd", "Button", "Dialog", "Spinner");
const { flushSync, mount, unmount } = await import("svelte");
const { default: Help } = await import("./Help.svelte");
const { onboarding } = await import("./state.svelte.ts");
const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

let h;
afterEach(() => {
	unmount(h);
	document.body.innerHTML = "";
	crewOnboarding.discard();
	ws.view = "worktree";
	onboarding.helpOpen = false;
});
const help = () => document.querySelector('[data-testid="help"]');
const button = (text) => [...document.querySelectorAll("button")].find((b) => b.textContent.includes(text));
const open = async () => {
	onboarding.helpOpen = true;
	h = flushSync(() => mount(Help, { target: document.body }));
	await until(help, "Help is up");
};

test("Help is about the screen that is open, and replays nothing", async () => {
	ws.view = "computers";
	await open();
	expect(help().textContent).toContain("Computers and servers");
	expect(help().textContent).toContain("A server is a computer that is always on");
	expect(crewOnboarding.open).toBe(false);
	expect(help().querySelector('[data-testid="pending-setup"]')).toBeNull();
});

test("a server setup left unfinished is resumed from Help where it was left", async () => {
	crewOnboarding.keep({ address: "me@box" });
	await open();
	expect(help().textContent).toContain("Finish adding me@box");
	button("Resume").click();
	expect(onboarding.helpOpen).toBe(false);
	expect([crewOnboarding.open, crewOnboarding.shape, crewOnboarding.draft.address]).toEqual([
		true,
		"dialog",
		"me@box",
	]);
});

test("a server that already has a crewmate is not offered as unfinished", async () => {
	crew.servers = [{ key: "ssh:atlas-crew@box", name: "box", ok: true, crewmates: [{ id: "a" }] }];
	crewOnboarding.keep({ address: "me@box", server: "ssh:atlas-crew@box" });
	await open();
	expect(help().querySelector('[data-testid="pending-setup"]')).toBeNull();
	crew.servers = [];
});
