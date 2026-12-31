// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Settings > Atlas Crew (#1318): only what belongs to this computer, plus the list of servers, each with Open settings.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.useRealKit("Button", "Select", "Switch", "TextField");

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: CrewSettings } = await import("./CrewSettings.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");

const srv = (key, name, over = {}) => ({ key, name, ok: true, conn: "ok", crewmates: [], ...over });
let done;
beforeEach(() => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		srv("ssh:atlas-crew@north", "atlas-crew@north"),
		srv("ssh:atlas-crew@south", "atlas-crew@south", { paused: true }),
	];
	updates.crewServer = null;
});
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
	// "Open settings" leaves a request for the workspace to show: no later file's workspace may find it.
	updates.crewServer = null;
});
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(CrewSettings, { target }));
	done = () => unmount(app);
	await tick();
	flushSync();
	return target;
}

test("the servers are on the Computers page: one line leads there, and nothing here writes to a server", async () => {
	const t = await render();
	const ids = [...t.querySelectorAll("[data-setting]")].map((r) => r.dataset.setting);
	expect(ids).toEqual([
		"crew-servers",
		"crew-github",
		"crew-dictation-key",
		"crew-celebrations",
		"crew-sounds",
		"crew-whats-new",
		"crew-onboarding",
	]);
	expect(t.textContent).not.toContain("north");
	for (const word of ["Telegram", "Pause crew", "Bypass", "Devices", "Short replies"])
		expect(t.textContent, word).not.toContain(word);
});

test("the dialog titles the page: this page has no title of its own", async () => {
	const t = await render();
	expect(t.querySelector("h2")).toBeNull();
});

test("Open goes to the Computers page", async () => {
	const t = await render();
	updates.open = true;
	const before = ws.view;
	t.querySelector("[data-setting=crew-servers] button").click();
	await tick();
	expect(ws.view).toBe("computers");
	expect(updates.open).toBe(false);
	ws.view = before;
});
