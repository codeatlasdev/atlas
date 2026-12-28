// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { chatBox } from "../../../../test/chatBox.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// One chat state serves every crewmate: what is typed belongs to the crewmate it was typed for (never sent to the
// next one opened), the thread of the one just opened starts at its end, a typed message is the answer while a
// question is open, and Stop is asked once. Real `ChatState` and `crew` store; only the Tauri boundary is scripted,
// and it records every host call.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let script: (cmd: string, args: Record<string, unknown>) => unknown = () => ({});
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		return script(a.cmd, a.args);
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());

const wire = (id: string, state: string, extra = {}) => ({
	id,
	ts: 1_700_000_000,
	source: "desktop",
	prompt: id,
	state,
	...extra,
});
const mate = (id: string, extra = {}) => ({
	id,
	name: id,
	role: "",
	agent: "omp",
	approval: "ask",
	state: "idle",
	queued: 0,
	...extra,
});
const open = (id: string) => (crew.selected = { hostKey: "", crewmateId: id, hostName: "Here" });
const sentTo = () => calls.filter((c) => c.cmd === "crewmate_task").map((c) => [c.args.id, c.args.prompt]);

beforeEach(() => {
	calls.length = 0;
	script = (cmd) => (cmd === "crewmate_task" ? { task: wire("t-new", "queued") } : { tasks: [] });
	crew.servers = [{ key: "", name: "Here", ok: true, crewmates: [mate("a"), mate("b")], paused: false }];
	crew.tasks = [];
	crew.tasksLoading = false;
	open("a");
});

describe("a draft per crewmate", () => {
	test("a dictated draft stays marked as dictated for its own crewmate only", () => {
		const chat = new ChatState();
		chat.follow();
		chat.dictation.dictated = true;
		open("b");
		chat.follow();
		expect(chat.dictation.dictated).toBe(false);
		open("a");
		chat.follow();
		expect(chat.dictation.dictated).toBe(true);
	});

	test("Edit request puts the task's words first, keeps the draft, and keeps /ui", async () => {
		const chat = new ChatState();
		chat.follow();
		chat.box = chatBox();
		chat.box.text = "and meanwhile";
		await chat.editTask({ ...wire("t1", "failed", { prompt: "fix the header", ui: true }), attachments: [] });
		expect(chat.box.text).toBe("/ui fix the header\nand meanwhile");
	});
});

describe("a message while a question is open", () => {
	const asking = (extra = {}) =>
		wire("t1", "running", {
			ask: { id: "ask-1", question: "Which?", options: [], allow_text: true, ...extra },
		});

	test("is the answer (crewmate_answer), shown as the answer, and never a queued task", async () => {
		crew.tasks = [asking()];
		const chat = new ChatState();
		chat.box = chatBox();
		await chat.send("staging");
		const answer = calls.find((c) => c.cmd === "crewmate_answer");
		expect(answer.args).toMatchObject({ id: "a", ask_id: "ask-1", text: "staging" });
		expect(sentTo()).toEqual([]);
		expect(chat.box.text).toBe("");
		expect(chat.sentAnswers["ask-1"]).toEqual({ kind: "text", value: "staging" });
	});

	test("the number of an option is the option, not its number as words", async () => {
		crew.tasks = [asking()];
		const chat = new ChatState();
		chat.box = chatBox();
		await chat.send("b", [], ["b"]);
		const answer = calls.find((c) => c.cmd === "crewmate_answer");
		expect(answer.args).toMatchObject({ ask_id: "ask-1", key: "b" });
		expect(answer.args.text).toBeUndefined();
		expect(chat.sentAnswers["ask-1"]).toEqual({ kind: "key", value: "b" });
	});

	test("a refused answer comes back to the box and is not shown as answered", async () => {
		crew.tasks = [asking()];
		script = (cmd) => {
			if (cmd === "crewmate_answer") throw new Error("the question is gone");
			return { tasks: [] };
		};
		const chat = new ChatState();
		chat.follow();
		chat.box = chatBox();
		await chat.send("staging");
		expect(chat.box.text).toBe("staging");
		expect(chat.sentAnswers["ask-1"]).toBeUndefined();
	});

	test("a question that takes no text, or one already answered, leaves the message a task", async () => {
		const chat = new ChatState();
		for (const task of [asking({ allow_text: false }), asking({ answered: { kind: "key", value: "x" } })]) {
			crew.tasks = [task];
			await chat.send("also run the tests");
		}
		expect(calls.some((c) => c.cmd === "crewmate_answer")).toBe(false);
		expect(sentTo()).toHaveLength(2);
	});
});

describe("Stop", () => {
	const running = () => {
		crew.servers = [
			{
				key: "",
				name: "Here",
				ok: true,
				crewmates: [mate("a", { state: "working", running_task: { id: "t1" } })],
				paused: false,
			},
		];
		crew.tasks = [wire("t1", "running")];
	};
	const cancels = () => calls.filter((c) => c.cmd === "crewmate_cancel");

	test("is sent once however many times it is pressed, and says it is stopping until the task has ended", async () => {
		running();
		const gate = Promise.withResolvers();
		script = (cmd) => {
			if (cmd === "crewmate_cancel") return gate.promise;
			if (cmd === "crewmate_tasks") return { tasks: [wire("t1", "running")] };
			if (cmd === "crewmate_list") return { crewmates: crew.servers[0].crewmates };
			return {};
		};
		const chat = new ChatState();
		const first = chat.stop();
		await until(() => cancels().length === 1, "the first Stop reached hostd");
		expect(chat.isStopping("t1")).toBe(true);
		void chat.stop();
		void chat.stop("t1");
		gate.resolve({});
		await first;
		expect(cancels()).toHaveLength(1);
		// hostd has not finished the task yet: still stopping, still not askable again.
		expect(chat.isStopping("t1")).toBe(true);
		crew.tasks = [wire("t1", "cancelled")];
		expect(chat.isStopping("t1")).toBe(false);
	});

	test("a Stop hostd refused can be pressed again", async () => {
		running();
		script = (cmd) => {
			if (cmd === "crewmate_cancel") throw new Error("offline");
			return { tasks: [wire("t1", "running")] };
		};
		const chat = new ChatState();
		await chat.stop();
		expect(chat.isStopping("t1")).toBe(false);
		await chat.stop();
		expect(cancels()).toHaveLength(2);
	});
});
