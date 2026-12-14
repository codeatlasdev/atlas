// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fixture from "../../../../../../testdata/crew/crewmate_task_attachments.json" with { type: "json" };
import { until } from "../../../../test/until.ts";

// The conversation plumbing: a message is in the thread the moment it is sent and is never lost, an answer never
// touches the draft, and a task list that arrives late never replaces the one of the crewmate now open. Real
// `ChatState` and `crew` store; only the Tauri boundary is scripted, and it records every host call.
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
const { expandKey } = await import("./taskView.ts");
const { clearAttachmentCache } = await import("#lib/crew/attachmentCache.ts");

const wire = (id: string, prompt: string, state = "queued", extra = {}) => ({
	id,
	ts: 1_700_000_000,
	source: "desktop",
	prompt,
	state,
	...extra,
});
const sent = () => calls.filter((c) => c.cmd === "crewmate_task");
const deferred = <T>() => Promise.withResolvers<T>();

beforeEach(() => {
	calls.length = 0;
	script = () => ({});
	clearAttachmentCache();
	crew.tasks = [];
	crew.tasksLoading = false;
	crew.selected = { hostKey: "", crewmateId: "c1" };
});

describe("optimistic send", () => {
	test("the message is in the thread, the composer is empty and the header is told before hostd answers", async () => {
		const gate = deferred();
		script = (cmd) => (cmd === "crewmate_task" ? gate.promise : { tasks: [] });
		const chat = new ChatState();
		chat.prompt = "fix the build";
		const p = chat.send();
		expect(chat.prompt).toBe("");
		expect(chat.pending).toMatchObject([{ prompt: "fix the build", state: "sending", images: 0 }]);
		expect(chat.sending).toBe(true);

		gate.resolve({ task: wire("t-new", "fix the build") });
		await p;
		// Reconciled with the real task: the bubble is the task now, not a second copy beside it.
		expect(chat.pending).toEqual([]);
		expect(chat.sending).toBe(false);
		expect(crew.tasks.map((t) => t.id)).toEqual(["t-new"]);
	});

	test("the task is in the list as soon as hostd answers, without waiting for the list to be read again", async () => {
		script = (cmd) => (cmd === "crewmate_task" ? { task: wire("t-new", "hi") } : new Promise(() => {}));
		const chat = new ChatState();
		chat.prompt = "hi";
		await chat.send();
		expect(crew.tasks.map((t) => t.id)).toEqual(["t-new"]);
		// hostd's seconds are the thread's milliseconds, as for a task read with the list.
		expect(crew.tasks[0].ts).toBe(1_700_000_000_000);
	});

	test("two quick messages reach hostd in the order they were typed", async () => {
		const first = deferred();
		script = (cmd, args) =>
			cmd === "crewmate_task"
				? args.prompt === "one"
					? first.promise
					: { task: wire("t2", "two") }
				: { tasks: [] };
		const chat = new ChatState();
		chat.prompt = "one";
		void chat.send();
		chat.prompt = "two";
		const second = chat.send();
		await until(() => sent().length === 1, "the first message posted");
		expect(chat.pending.map((p) => p.prompt)).toEqual(["one", "two"]);
		first.resolve({ task: wire("t1", "one") });
		await second;
		expect(sent().map((c) => c.args.prompt)).toEqual(["one", "two"]);
	});

	test("an empty or blank draft sends nothing", async () => {
		const chat = new ChatState();
		chat.prompt = "   \n";
		await chat.send();
		expect(sent()).toHaveLength(0);
		expect(chat.pending).toEqual([]);
	});

	test("a bare /ui is not a task: it is said, and what was typed stays in the box", async () => {
		const chat = new ChatState();
		chat.prompt = "/ui";
		await chat.send();
		expect(sent()).toHaveLength(0);
		expect(chat.prompt).toBe("/ui");
	});
});

describe("a message that did not go", () => {
	test("stays in the thread as not sent, with the reason, and the composer is not refilled behind the person's back", async () => {
		script = (cmd) => {
			if (cmd === "crewmate_task") throw new Error("Your computer did not answer");
			return { tasks: [] };
		};
		const chat = new ChatState();
		chat.prompt = "fix the build";
		await chat.send();
		expect(chat.pending).toMatchObject([
			{ prompt: "fix the build", state: "failed", error: "Your computer did not answer" },
		]);
		expect(chat.sending).toBe(false);
		expect(chat.prompt).toBe("");
	});

	test("Edit puts the words (and the images) back in the box and takes the bubble away", async () => {
		script = (cmd) => {
			if (cmd === "crewmate_task") throw new Error("offline");
			return { tasks: [] };
		};
		const chat = new ChatState();
		chat.prompt = "/ui the header is cut off";
		chat.images = [{ name: "a.png", mime: "image/png", bytes: new Uint8Array([1, 2, 3]) }];
		await chat.send();
		const [p] = chat.pending;
		chat.edit(p.id);
		expect(chat.prompt).toBe("/ui the header is cut off");
		expect(chat.images.map((i) => i.name)).toEqual(["a.png"]);
		expect(chat.pending).toEqual([]);
	});

	test("Edit keeps what the person has typed since: the failed words go first, the draft is not lost", async () => {
		script = (cmd) => {
			if (cmd === "crewmate_task") throw new Error("offline");
			return { tasks: [] };
		};
		const chat = new ChatState();
		chat.prompt = "first try";
		await chat.send();
		chat.prompt = "and meanwhile";
		chat.edit(chat.pending[0].id);
		expect(chat.prompt).toBe("first try\nand meanwhile");
	});

	test("an edited dictated message is still marked as dictated when it is sent again", async () => {
		script = (cmd) => {
			if (cmd === "crewmate_task") throw new Error("offline");
			return { tasks: [] };
		};
		const chat = new ChatState();
		chat.prompt = "open src/main.rs";
		chat.dictation.dictated = true;
		await chat.send();
		expect(chat.dictation.dictated).toBe(false);
		chat.edit(chat.pending[0].id);
		expect(chat.prompt).toBe("open src/main.rs");
		expect(chat.dictation.dictated).toBe(true);
	});

	test("Retry sends the same words with the same images and the same command id, and the bubble becomes the task", async () => {
		let failing = true;
		script = (cmd, args) => {
			if (cmd === "crewmate_task") {
				if (failing) throw new Error("offline");
				return { task: wire("t1", args.prompt) };
			}
			return { tasks: [] };
		};
		const chat = new ChatState();
		chat.prompt = "look at this";
		chat.images = [{ name: "a.png", mime: "image/png", bytes: new Uint8Array([1, 2, 3]) }];
		await chat.send();
		failing = false;
		await chat.retryPending(chat.pending[0].id);
		const [first, again] = sent();
		expect(again.args.command_id).toBe(first.args.command_id);
		expect(again.args.attachments).toHaveLength(1);
		expect(again.args.attachments[0].name).toBe("a.png");
		expect(chat.pending).toEqual([]);
		expect(crew.tasks.map((t) => t.id)).toEqual(["t1"]);
	});
});

describe("answers never touch the draft", () => {
	test("answering an ask card sends the answer and leaves what is being typed, and its images, alone", async () => {
		script = (cmd, args) => (cmd === "crewmate_task" ? { task: wire("t9", args.prompt) } : { tasks: [] });
		const chat = new ChatState();
		chat.prompt = "a long thought I am still writing";
		chat.images = [{ name: "a.png", mime: "image/png", bytes: new Uint8Array([1]) }];
		await chat.sendText("Yes, go ahead");
		expect(sent().map((c) => c.args.prompt)).toEqual(["Yes, go ahead"]);
		expect(sent()[0].args.attachments).toEqual([]);
		expect(chat.prompt).toBe("a long thought I am still writing");
		expect(chat.images).toHaveLength(1);
	});

	test("an answer that fails does not land in the box over the draft either", async () => {
		script = (cmd) => {
			if (cmd === "crewmate_task") throw new Error("offline");
			return { tasks: [] };
		};
		const chat = new ChatState();
		chat.prompt = "my draft";
		await chat.sendText("Yes");
		expect(chat.prompt).toBe("my draft");
		expect(chat.pending).toMatchObject([{ prompt: "Yes", state: "failed" }]);
	});
});

describe("retrying a task that failed", () => {
	const failed = () => ({
		...fixture.task,
		id: "t-failed",
		state: "failed",
		ts: 1_700_000_000_000,
		prompt: "the header is cut off on this screen",
		attachments: [
			...fixture.task.attachments,
			{ ...fixture.task.attachments[0], name: "capture.png", source: "agent" },
		],
	});

	test("goes out with the images the person sent, not the ones the agent captured", async () => {
		script = (cmd, args) => {
			if (cmd === "crewmate_attachment") return fixture.attachment;
			if (cmd === "crewmate_task") return { task: wire("t-retry", args.prompt) };
			return { tasks: [] };
		};
		const chat = new ChatState();
		await chat.retryTask(failed());
		const task = sent()[0].args;
		expect(task.prompt).toBe("the header is cut off on this screen");
		// The two owner images of the fixture, the agent's capture left out.
		expect(task.attachments.map((a) => a.name)).toEqual(["IMG_0412.png", "marked.jpg"]);
		expect(task.attachments.every((a) => a.data_b64)).toBe(true);
	});

	test("an image that cannot be read again is said and nothing goes out without it", async () => {
		script = (cmd) => {
			if (cmd === "crewmate_attachment") throw new Error("gone");
			return { tasks: [] };
		};
		const chat = new ChatState();
		await chat.retryTask(failed());
		expect(sent()).toHaveLength(0);
		expect(chat.pending).toEqual([]);
	});
});

describe("the task list of the crewmate that is open", () => {
	test("a list that arrives after the person moved on is dropped, whatever the order the answers come in", async () => {
		const a = deferred();
		const b = deferred();
		script = (cmd, args) => (cmd === "crewmate_tasks" ? (args.id === "c1" ? a.promise : b.promise) : {});
		crew.selected = { hostKey: "", crewmateId: "c1" };
		const first = crew.loadTasks();
		crew.selected = { hostKey: "", crewmateId: "c2" };
		const second = crew.loadTasks();
		// The newer request answers first, then the stale one.
		b.resolve({ tasks: [wire("of-c2", "second crewmate")] });
		await second;
		expect(crew.tasks.map((t) => t.id)).toEqual(["of-c2"]);
		expect(crew.tasksLoading).toBe(false);
		a.resolve({ tasks: [wire("of-c1", "first crewmate")] });
		await first;
		expect(crew.tasks.map((t) => t.id)).toEqual(["of-c2"]);
	});

	test("loading follows the latest request only: an older answer does not end it", async () => {
		const a = deferred();
		const b = deferred();
		script = (cmd, args) => (cmd === "crewmate_tasks" ? (args.id === "c1" ? a.promise : b.promise) : {});
		crew.selected = { hostKey: "", crewmateId: "c1" };
		const first = crew.loadTasks();
		crew.selected = { hostKey: "", crewmateId: "c2" };
		const second = crew.loadTasks();
		a.resolve({ tasks: [wire("of-c1", "x")] });
		await first;
		expect(crew.tasksLoading).toBe(true);
		b.resolve({ tasks: [] });
		await second;
		expect(crew.tasksLoading).toBe(false);
	});

	test("selecting another crewmate clears the list at once, so the previous one's tasks never show under the new name", async () => {
		crew.servers = [{ key: "", name: "Here", ok: true, crewmates: [], paused: false }];
		crew.tasks = [wire("old", "old") as never];
		const gate = deferred();
		script = (cmd) => (cmd === "crewmate_tasks" ? gate.promise : {});
		crew.selected = { hostKey: "", crewmateId: "c1", hostName: "Here" };
		const p = crew.select("", "c2");
		expect(crew.tasks).toEqual([]);
		gate.resolve({ tasks: [] });
		await p;
	});
});

describe("hasPendingAsk", () => {
	const ask = (id: string) => ({
		id,
		state: "done",
		result: JSON.stringify({ ask: { id: "q", question: "Which one?", options: [{ key: "a", title: "A" }] } }),
	});

	test("the newest task's open question is pending until it is dismissed", () => {
		const chat = new ChatState();
		expect(chat.hasPendingAsk([ask("t1")])).toBe(true);
		chat.setExpanded(expandKey.dismissed("t1"), true);
		expect(chat.hasPendingAsk([ask("t1")])).toBe(false);
	});

	test("an answer in flight is not a question still waiting", async () => {
		const gate = deferred();
		script = (cmd) => (cmd === "crewmate_task" ? gate.promise : { tasks: [] });
		const chat = new ChatState();
		const p = chat.sendText("A");
		expect(chat.hasPendingAsk([ask("t1")])).toBe(false);
		gate.resolve({ task: wire("t2", "A") });
		await p;
	});

	test("a plain reply, or no task, is no question", () => {
		const chat = new ChatState();
		expect(chat.hasPendingAsk([])).toBe(false);
		expect(chat.hasPendingAsk([{ id: "t", state: "done", result: "All done." }])).toBe(false);
	});
});
