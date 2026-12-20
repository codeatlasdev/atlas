// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// #682: hostd answers a repeat of a mutating crew command with the first result, so what matters on this side is
// which id each attempt carries. Real store and chat state; only the Tauri boundary is stubbed, so the arguments
// are the wire shape hostd parses.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let failNext = 0;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (failNext > 0 && !a.cmd.endsWith("_tasks") && a.cmd !== "crewmate_list") {
			failNext--;
			throw new Error("Your computer did not answer");
		}
		return a.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

// The failed sends below raise error toasts: into the kit's real queue they would still be there for the next file that
// reads it (#1190: CornerCards.test.ts), so they go to the shared no-op toast.
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { ChatState } = await import("./chat/chat.svelte.ts");

const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd).map((c) => c.args.command_id);

beforeEach(() => {
	calls.length = 0;
	failNext = 0;
	crew.selected = { hostKey: "", crewmateId: "c1" };
});

describe("command ids", () => {
	test("a task sent again after a failure carries the same id; a new task, a new one", async () => {
		failNext = 1;
		await expect(crew.sendTask("fix the build")).rejects.toThrow();
		await crew.sendTask("fix the build");
		await crew.sendTask("fix the build");
		await crew.sendTask("something else");
		const [first, retry, again, other] = sent("crewmate_task");
		expect(typeof first).toBe("string");
		expect(retry).toBe(first);
		// The retry succeeded: the same words typed later are a new action.
		expect(again).not.toBe(first);
		expect(other).not.toBe(again);
	});

	test("a card answer retried after a failure reuses its id, whatever the value (it can be a secret)", async () => {
		const chat = new ChatState();
		failNext = 1;
		await chat.answerAction("t1", "c1", "s3cret-value");
		await chat.answerAction("t1", "c1", "s3cret-value");
		const [first, retry] = sent("crewmate_action_answer");
		expect(retry).toBe(first);
		await chat.answerAction("t2", "c1", "x");
		expect(sent("crewmate_action_answer")[2]).not.toBe(first);
	});

	test("cancel, ask answer and approval retry with their id too", async () => {
		const chat = new ChatState();
		failNext = 1;
		await chat.cancelAction("t1", "c1");
		await chat.cancelAction("t1", "c1");
		const [c1, c2] = sent("crewmate_cancel");
		expect(c2).toBe(c1);

		failNext = 1;
		await expect(crew.crewmateAnswer("ask-1", { key: "a" })).rejects.toThrow();
		await crew.crewmateAnswer("ask-1", { key: "a" });
		const [a1, a2] = sent("crewmate_answer");
		expect(a2).toBe(a1);

		const answer = { allow: true, scope: "once" };
		failNext = 1;
		await expect(crew.approve("crew:c1:t1", "req-1", answer)).rejects.toThrow();
		await crew.approve("crew:c1:t1", "req-1", answer);
		const [p1, p2] = sent("agent_approve");
		expect(p2).toBe(p1);
		expect(new Set([c1, a1, p1]).size).toBe(3);
	});
});
