// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { realKitExports, stubKit } from "../../../test/mockModule.ts";
import events from "../__fixtures__/machine_pressure.json";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));

// The store `CornerStack` draws, not a stub of it.
const kit = await realKitExports();
await stubKit(() => ({ ...kit }));
const { PressureNotice } = await import("./pressureNotice.ts");

const [started, over] = events;
const on = { enabled: true, sound: true, suppressWhenFocused: true, pressure: true };
const shown = () => kit.toast.items.map((t) => t.message);
const later = () => new Promise((r) => setTimeout(r, 20));
afterEach(() => kit.toast.items.forEach((t) => kit.toast.remove(t.id)));

test("the warning stays until the episode is over, then only the note that it is remains", async () => {
	const notice = new PressureNotice();
	notice.handle(started, on, true);
	await later();
	expect(shown()).toEqual(["This computer is running out of memory"]);
	notice.handle(over, on, true);
	expect(shown()).toEqual(["The computer has memory to spare again"]);
});

test("switching the warning off meanwhile still takes it down when the episode ends", async () => {
	const notice = new PressureNotice();
	notice.handle(started, on, true);
	await later();
	expect(shown()).toHaveLength(1);
	notice.handle(over, { ...on, pressure: false }, true);
	expect(shown()).toEqual([]);
});
