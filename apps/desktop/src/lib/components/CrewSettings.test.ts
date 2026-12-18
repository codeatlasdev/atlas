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

test("it lists each server with Open settings, and holds no row that writes to a server", async () => {
	const t = await render();
	const ids = [...t.querySelectorAll("[data-setting]")].map((r) => r.dataset.setting);
	expect(ids).toEqual([
		"crew-servers",
		"crew-add",
		"crew-github",
		"crew-dictation-key",
		"crew-celebrations",
		"crew-sounds",
		"crew-onboarding",
	]);
	const open = [...t.querySelectorAll("button")].filter((b) => b.textContent.trim() === "Open settings");
	expect(open).toHaveLength(2);
	expect(t.textContent).toContain("north");
	expect(t.textContent).toContain("south");
	expect(t.textContent).toContain("Online · Paused");
	// Nothing of a server's own settings.
	for (const word of ["Telegram", "Pause crew", "Bypass", "Devices", "Short replies"])
		expect(t.textContent, word).not.toContain(word);
});

test("the dialog titles the page: this page has no title of its own", async () => {
	const t = await render();
	expect(t.querySelector("h2")).toBeNull();
});

test("Open settings asks for that server's page, not the other's", async () => {
	const t = await render();
	const open = [...t.querySelectorAll("button")].filter((b) => b.textContent.trim() === "Open settings");
	open[1].click();
	await tick();
	expect(updates.crewServer).toEqual({ hostKey: "ssh:atlas-crew@south" });
	expect(updates.open).toBe(false);
});
