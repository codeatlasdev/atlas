// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { chatBox } from "../../../../test/chatBox.ts";
import { tauriMock } from "../../../../test/tauri.ts";

// What goes on the wire for a follow-up (dogfood 2, N3): `crewmate_task` carries `follow_up_of` with the id of the finished
// task, hostd starts the task from that task's work and writes its request and reply into the prompt, so the prompt sent is only
// the person's words. Real `ChatState` and `crew.sendTask`; only the Tauri boundary is stubbed, and it records every host call.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());

const sent = () => calls.filter((c) => c.cmd === "crewmate_task");
const done = {
	id: "t-first",
	ts: 1_700_000_000,
	source: "desktop",
	state: "done",
	prompt:
		'Edit README.md: append a second line saying "Run the tests with bun test before you push"\nthen stop',
};

beforeEach(() => {
	calls.length = 0;
	crew.tasks = [done];
	crew.selected = { hostKey: "", crewmateId: "c1" };
});

describe("Follow up", () => {
	test("the next message names the task it continues, once: the one after it is a plain task again", async () => {
		const chat = new ChatState();
		chat.startFollowUp(done);
		// The box names the whole first line; it is the box's CSS that clips it, not a cut at 60 characters mid-word.
		expect(chat.followUp).toEqual({
			id: "t-first",
			label: 'Edit README.md: append a second line saying "Run the tests with bun test before you push"',
		});
		await chat.send("now add a third line");
		expect(sent()[0].args).toMatchObject({ prompt: "now add a third line", follow_up_of: "t-first" });
		expect(chat.followUp).toBeNull();

		await chat.send("and something else");
		expect(sent()[1].args).not.toHaveProperty("follow_up_of");
	});

	test("the ✕ of the box makes the message a plain task, and opening another crewmate drops it", async () => {
		const chat = new ChatState();
		chat.startFollowUp(done);
		chat.followUp = null;
		await chat.send("unrelated");
		expect(sent()[0].args).not.toHaveProperty("follow_up_of");

		chat.startFollowUp(done);
		crew.selected = { hostKey: "", crewmateId: "c2" };
		chat.follow();
		expect(chat.followUp).toBeNull();
	});

	test("retrying a follow-up that failed is still a follow-up of the same task", async () => {
		const chat = new ChatState();
		await chat.retryTask({
			...done,
			id: "t-second",
			state: "failed",
			prompt: "now add a third line",
			follow_up_of: "t-first",
		});
		expect(sent()[0].args).toMatchObject({ prompt: "now add a third line", follow_up_of: "t-first" });
	});

	test("words taken back into the box to be changed keep the task they continued", async () => {
		const chat = new ChatState();
		chat.box = chatBox();
		await chat.editTask({
			...done,
			id: "t-second",
			state: "failed",
			prompt: "now add a third line",
			follow_up_of: "t-first",
		});
		expect(chat.box.text).toBe("now add a third line");
		expect(chat.followUp?.id).toBe("t-first");
	});
});
