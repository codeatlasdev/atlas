// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Forgetting a memory line: gone at once, back on a refused save, and Undo puts it where it was.
let saved: string[] = [];
let fail: string | null = null;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: { text?: string } }) => {
		if (a.cmd === "crewmate_memory_set") {
			if (fail) throw new Error(fail);
			saved.push(a.args.text);
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();
const { CrewmateSettings } = await import("./settings.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const MEMORY = "# Notes\n- uses bun\n- prefers small PRs\n- ships on Fridays\n";
let s: InstanceType<typeof CrewmateSettings>;
beforeEach(() => {
	saved = [];
	fail = null;
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "box" };
	s = new CrewmateSettings();
	s.memory = s.memorySaved = MEMORY;
});

describe("forgetting a line", () => {
	test("leaves the memory at once, and Undo puts the same line back in the same place", async () => {
		const raw = await s.forgetMemoryLine(2);
		expect(raw).toBe("- prefers small PRs");
		expect(saved.at(-1)).toBe("# Notes\n- uses bun\n- ships on Fridays\n");
		expect(await s.restoreMemoryLine(2, raw)).toBe(true);
		expect(saved.at(-1)).toBe(MEMORY);
		expect(s.memory).toBe(MEMORY);
	});

	test("a save the server refuses brings the line back and says why", async () => {
		fail = "disk full";
		expect(await s.forgetMemoryLine(1)).toBeNull();
		expect(s.memory, "still in the crewmate's memory, so still listed").toBe(MEMORY);
		expect(s.memoryField.error).toContain("disk full");
	});

	test("Undo after the memory got shorter puts the line at the end instead of losing it", async () => {
		const raw = await s.forgetMemoryLine(3);
		s.memory = s.memorySaved = "# Notes\n";
		await s.restoreMemoryLine(3, raw);
		expect(s.memory).toContain("- ships on Fridays");
	});
});
