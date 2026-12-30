// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import fixture from "../../../../../testdata/crew/crewmate_task_side.json" with { type: "json" };

// A message answered beside a busy crewmate's work: what the thread says of it, and what the chat sends. Real `ChatState`,
// `crew.sendTask` and turn view over the tasks hostd really serializes (`crewmate_task_side.json`); only the Tauri boundary
// is stubbed.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { ChatState } = await import("./chat/chat.svelte.ts");
const { createTurns } = await import("./chat/turns.ts");
const { viewTurn } = await import("#lib/chat/view.ts");
const { doingLine, sideNote } = await import("./side.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { normalizeTask } = await import("./wire.ts");

const from = (name: keyof typeof fixture, over = {}) => ({ ...normalizeTask(fixture[name]), ...over });

afterEach(() => crew.dispose());
beforeEach(() => {
	calls.length = 0;
	crew.selected = { hostKey: "", crewmateId: "c1" };
});

const sent = () => calls.filter((c) => c.cmd === "crewmate_task").map((c) => c.args);
const words = (t) => {
	const ctx = () => ({
		answered: () => undefined,
		stopping: false,
		full: false,
		setup: false,
		before: false,
	});
	const [data] = createTurns()([t], new Map(), [], ctx);
	return viewTurn(data.turn, data.input)
		.blocks.filter((b) => b.kind === "message")
		.map((b) => b.item.text);
};

describe("what the thread says", () => {
	test("a queued message shows the crewmate's answer as its words", () => {
		expect(words(from("after"))).toEqual(["I write it after the coupon."]);
	});

	test("an answer that settled the message is said once, as the reply", () => {
		expect(words(from("now"))).toEqual(["Yes, the tests are running."]);
	});

	test("the answer stays above the work's own reply once the message ran", () => {
		const ran = from("after", { state: "done", reply: "Done: 2 files.", finished_at: 1_700_000_009_000 });
		expect(words(ran)).toEqual(["I write it after the coupon.", "Done: 2 files."]);
	});

	test("a message still being answered does not say it is queued", () => {
		const ctx = () => ({
			answered: () => undefined,
			stopping: false,
			full: false,
			setup: false,
			before: false,
		});
		const [data] = createTurns()([from("answering")], new Map(), [], ctx);
		const view = viewTurn(data.turn, data.input);
		expect(data.input.sent.state).toBeUndefined();
		expect(view.live).toBeUndefined();
	});

	test("the receipt shows while the answer is written and goes once the task runs without one", () => {
		expect(sideNote(from("answering"))).toMatchObject({ receipt: true });
		expect(sideNote(from("unanswered"))).toMatchObject({ receipt: true });
		expect(sideNote(from("unanswered", { state: "running" }))).toBeNull();
		expect(doingLine(from("answering").side, 1_700_000_000_000)).toBe(
			"On: fix the coupon · step 4 of 5 · 12m",
		);
	});
});

describe("what the chat sends", () => {
	test("a message lets the crewmate answer it at once", async () => {
		await new ChatState().send("status?");
		expect(sent()[0]).toMatchObject({ prompt: "status?", route: "auto" });
	});

	test("'also do it next' sends the same words as work", async () => {
		await new ChatState().doAfter(from("now", { prompt: "rename the cart" }));
		expect(sent()[0]).toMatchObject({ prompt: "rename the cart", route: "after" });
	});

	test("a task started elsewhere in the app is a plain task", async () => {
		await crew.sendTask("review the pull request");
		expect(sent()[0]).not.toHaveProperty("route");
	});
});
