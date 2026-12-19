// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { join } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

// The Crew's system notifications obey Settings → Notifications like every agent notification (they ignored it, played
// the system sound on top of the Crew chime, and fired for the chat being looked at). Only the Tauri boundary is fake.
const notify = { enabled: true, sound: true, suppressWhenFocused: true };
await mockModule(join(import.meta.dir, "agents.svelte.ts"), () => ({ agents: { notify } }));
const sent: { title: string; body: string; sound: boolean }[] = [];
let handler: (e: { payload: unknown }) => void;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: Record<string, unknown>) => {
		if (cmd === "agent_notify") sent.push(a);
		if (cmd === "crew_servers_list") return [];
		if (cmd === "host_call") return { crewmates: [], tasks: [] };
		return undefined;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	// Only the host stream feeds these tests; the store also listens for a server taking this computer's access away.
	listen: async (n: string, fn: typeof handler) => (n === "host://event" && (handler = fn), () => {}),
}));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { crew } = await import("./crew.svelte.ts");
const { crewSounds } = await import("../crew/sound.svelte.ts");
const { until } = await import("../../../test/until.ts");

const mate = {
	id: "c1",
	name: "Ana",
	role: "",
	agent: "omp",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
};
const done = (id = "t1") => ({
	payload: { ev: "crewmate_task", crewmate_id: "c1", task: { id, state: "done", result: "All good" } },
});
let focus: ReturnType<typeof spyOn>;
beforeEach(async () => {
	sent.length = 0;
	Object.assign(notify, { enabled: true, sound: true, suppressWhenFocused: true });
	crewSounds.pref = "off";
	await crew.init();
	// `init` loads the settings store ahead; the one stubbed here is already loaded.
	await import("./agents.svelte.ts");
	for (let i = 0; i < 20; i++) await Promise.resolve();
	crew.servers = [{ key: "", name: "This computer", crewmates: [{ ...mate }], ok: true, conn: "ok" }];
	crew.selected = null;
	crew.chatInFront = false;
	focus = spyOn(document, "hasFocus").mockReturnValue(true);
});
afterEach(() => {
	crew.dispose();
	focus.mockRestore();
});

test("a finished task while you are away notifies in words, with the system sound when no Crew chime plays it", async () => {
	handler(done());
	await until(() => sent.length === 1, "the notification");
	expect(sent[0]).toEqual({ title: "Ana finished a task", body: "All good", sound: true });
});

test("nothing when notifications are off, and nothing for the chat in front of you", async () => {
	notify.enabled = false;
	handler(done("t1"));
	notify.enabled = true;
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "This computer" };
	crew.chatInFront = true;
	handler(done("t2"));
	// A third that does notify (another crewmate is open) proves the first two were dropped, not slow.
	crew.selected = null;
	handler(done("t3"));
	await until(() => sent.length >= 1, "the one that was not suppressed");
	expect(sent).toHaveLength(1);
});

test("one sound per event: the system sound steps aside when the Crew chime plays that event", async () => {
	crewSounds.pref = "all";
	handler(done());
	await until(() => sent.length === 1, "the notification");
	expect(sent[0].sound).toBe(false);
	handler({
		payload: { ev: "crewmate_task", crewmate_id: "c1", task: { id: "t9", state: "failed", error: "boom" } },
	});
	await until(() => sent.length === 2, "the failure");
	// A failure has no chime: the system sound is its only one.
	expect(sent[1]).toEqual({ title: "Ana: task failed", body: "boom", sound: true });
});

test("a held call says which tool, and a window that is not focused is notified even for the open chat", async () => {
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "This computer" };
	crew.chatInFront = true;
	focus.mockReturnValue(false);
	handler({ payload: { ev: "agent_approval", pane_key: "crew:c1:t1", tool_name: "Bash" } });
	await until(() => sent.length === 1, "the approval notification");
	expect(sent[0]).toEqual({ title: "Ana needs you", body: "Wants to run Bash", sound: true });
});
