// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Dogfood round 3 (B-G4): after Stop the thread showed the task cancelled with its review card while the header, which
// reads the crewmate's row (refreshed a moment later), still said "Working". The open crewmate is read together with the
// tasks the thread shows.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { crew } = await import("./crew.svelte.ts");

const working = {
	id: "c1",
	name: "Ana",
	role: "",
	agent: "claude",
	approval: "ask",
	mode: "ask",
	state: "working",
	queued: 0,
	running_task: { id: "t1" },
};

function open(tasks) {
	crew.servers = [{ key: "h", name: "box", ok: true, crewmates: [working] }];
	crew.selected = { hostKey: "h", crewmateId: "c1", hostName: "box" };
	crew.tasks = tasks;
}

describe("the open crewmate follows the task the thread shows", () => {
	test("a running task: working, with its task", () => {
		open([{ id: "t1", ts: 1, state: "running" }]);
		expect(crew.selectedCrewmate.state).toBe("working");
		expect(crew.selectedCrewmate.running_task?.id).toBe("t1");
	});

	test("the same task cancelled: idle and no running task, before the crewmate list is read again", () => {
		open([{ id: "t1", ts: 1, state: "cancelled" }]);
		expect(crew.selectedCrewmate.state).toBe("idle");
		expect(crew.selectedCrewmate.running_task).toBeUndefined();
	});
});
