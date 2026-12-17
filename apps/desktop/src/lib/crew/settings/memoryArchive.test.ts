// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Moving the oldest notes to the archive (#1066): what the owner is told for each answer of hostd, and that the notes
// are read again afterwards so the size on screen is the new one.
let calls: { cmd: string; args: Record<string, unknown> }[] = [];
let archiveError: { code: string } | null = null;
let size = 70_000;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd === "crewmate_memory_archive") {
			if (archiveError) throw Object.assign(new Error("refused"), archiveError);
			size = 40_000;
			return { moved_bytes: 30_000, kept_bytes: 40_000, archive_bytes: 30_000 };
		}
		if (a.cmd === "crewmate_memory") {
			return {
				text: "# Notes\n",
				memory: { bytes: size, cap: 65536, over: size > 65536, archive_bytes: size < 65536 ? 30_000 : 0 },
			};
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();
const { CrewmateSettings } = await import("./settings.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

let s: InstanceType<typeof CrewmateSettings>;
beforeEach(async () => {
	calls = [];
	archiveError = null;
	size = 70_000;
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "box" };
	s = new CrewmateSettings();
	await s.loadMemory();
});

describe("the size of the notes", () => {
	test("is read with the notes and says when it is over the cap", () => {
		expect(s.memoryInfo).toEqual({ bytes: 70_000, cap: 65536, over: true, archive_bytes: 0 });
	});

	test("moving the oldest notes reads them again, so the size shown is the new one", async () => {
		expect(await s.archiveMemory()).toEqual({ moved: 30_000 });
		expect(s.memoryInfo).toEqual({ bytes: 40_000, cap: 65536, over: false, archive_bytes: 30_000 });
		expect(calls.map((c) => c.cmd)).toContain("crewmate_memory_archive");
	});

	test("a task running and nothing to move are answers, not errors", async () => {
		archiveError = { code: "crew.memory.busy" };
		expect(await s.archiveMemory()).toBe("busy");
		archiveError = { code: "crew.memory.small" };
		expect(await s.archiveMemory()).toBe("small");
		archiveError = { code: "fs.io" };
		await expect(s.archiveMemory()).rejects.toThrow("refused");
	});
});
