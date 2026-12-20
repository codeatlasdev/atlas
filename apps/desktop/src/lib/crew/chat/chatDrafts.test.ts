// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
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
const png = (name: string) => ({ name, mime: "image/png", bytes: new Uint8Array([1]) });

beforeEach(() => {
	calls.length = 0;
	script = (cmd) => (cmd === "crewmate_task" ? { task: wire("t-new", "queued") } : { tasks: [] });
	crew.servers = [{ key: "", name: "Here", ok: true, crewmates: [mate("a"), mate("b")], paused: false }];
	crew.tasks = [];
	crew.tasksLoading = false;
	open("a");
});

describe("a draft per crewmate", () => {
	test("typed to A, left for B and back: A's words and images come back, B starts empty, and each send goes to its own crewmate", async () => {
		const chat = new ChatState();
		chat.follow();
		chat.prompt = "deploy to prod";
		chat.images = [png("a.png")];

		open("b");
		chat.follow();
		expect(chat.prompt).toBe("");
		expect(chat.images).toEqual([]);
		chat.prompt = "review my PR";
		await chat.send();

		open("a");
		chat.follow();
		expect(chat.prompt).toBe("deploy to prod");
		expect(chat.images.map((i) => i.name)).toEqual(["a.png"]);
		await chat.send();
		expect(sentTo()).toEqual([
			["b", "review my PR"],
			["a", "deploy to prod"],
		]);
	});

	test("a send that happens before the view noticed the switch never carries the previous crewmate's draft", async () => {
		const chat = new ChatState();
		chat.follow();
		chat.prompt = "deploy to prod";
		open("b");
		await chat.send();
		expect(sentTo()).toEqual([]);
		open("a");
		chat.follow();
		expect(chat.prompt).toBe("deploy to prod");
	});

	test("a dictated draft stays marked as dictated for its own crewmate only", () => {
		const chat = new ChatState();
		chat.follow();
		chat.prompt = "spoken words";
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
		chat.prompt = "and meanwhile";
		await chat.editTask({ ...wire("t1", "failed", { prompt: "fix the header", ui: true }), attachments: [] });
		expect(chat.prompt).toBe("/ui fix the header\nand meanwhile");
	});
});

describe("the thread of the crewmate just opened", () => {
	test("starts at its end, with no Jump to present left over from the one before", async () => {
		const chat = new ChatState();
		chat.follow();
		chat.threadEl = { scrollTop: 120, scrollHeight: 4000, clientHeight: 600 };
		chat.atBottom = false;
		chat.jumpVisible = true;
		open("b");
		chat.follow();
		expect(chat.atBottom).toBe(true);
		expect(chat.jumpVisible).toBe(false);
		await until(() => chat.threadEl.scrollTop === 4000, "the thread scrolled to its end");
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
		chat.prompt = "staging";
		await chat.send();
		const answer = calls.find((c) => c.cmd === "crewmate_answer");
		expect(answer.args).toMatchObject({ id: "a", ask_id: "ask-1", text: "staging" });
		expect(sentTo()).toEqual([]);
		expect(chat.prompt).toBe("");
		expect(chat.sentAnswers["ask-1"]).toEqual({ kind: "text", value: "staging" });
	});

	test("a refused answer comes back to the box and is not shown as answered", async () => {
		crew.tasks = [asking()];
		script = (cmd) => {
			if (cmd === "crewmate_answer") throw new Error("the question is gone");
			return { tasks: [] };
		};
		const chat = new ChatState();
		chat.prompt = "staging";
		await chat.send();
		expect(chat.prompt).toBe("staging");
		expect(chat.sentAnswers["ask-1"]).toBeUndefined();
	});

	test("a question that takes no text, or one already answered, leaves the message a task", async () => {
		const chat = new ChatState();
		for (const task of [asking({ allow_text: false }), asking({ answered: { kind: "key", value: "x" } })]) {
			crew.tasks = [task];
			chat.prompt = "also run the tests";
			await chat.send();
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
