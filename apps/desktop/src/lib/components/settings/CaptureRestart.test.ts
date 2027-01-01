// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import capture from "../../__fixtures__/capture-prefs.json";

// His report (P0792): "no permission" after he had granted it. macOS applies the Screen Recording grant only to a
// new process, so the row that says "Not granted" offers the restart itself, through the app's one restart command.
let granted = false;
const calls = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => {
		calls.push(cmd);
		return {
			shots_prefs: capture.prefs,
			shots_presets: capture.presets,
			shots_permission: { granted },
			shots_record_capabilities: { systemAudio: false, microphone: true, reason: "" },
			shots_history: { entries: [] },
			dock_prefs: { enabled: true, summon: "", toggle: "" },
			hotkey_check: { kind: "ok" },
		}[cmd];
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button", "StatusChip");
const { flushSync, mount, unmount } = await import("svelte");
const { default: CaptureSettings } = await import("./CaptureSettings.svelte");

async function permissionRow() {
	const target = document.createElement("div");
	document.body.append(target);
	const page = mount(CaptureSettings, { target });
	for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
	flushSync();
	const row = target.querySelector('[data-setting="capture-permission"]');
	return { row, done: () => (unmount(page), target.remove()) };
}
const restart = (row) =>
	[...row.querySelectorAll("button")].find((b) => b.textContent.trim() === "Restart Atlas");

test("without the grant the permission row restarts Atlas through the relaunch command", async () => {
	granted = false;
	const { row, done } = await permissionRow();
	restart(row).click();
	await new Promise((r) => setTimeout(r, 0));
	expect(calls).toContain("relaunch");
	done();
});

test("with the grant there is nothing to restart for", async () => {
	granted = true;
	const { row, done } = await permissionRow();
	expect(row.textContent).toContain("Granted");
	expect(restart(row)).toBeUndefined();
	done();
});
