// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The thread against the real component, the real `ChatState` and the real store: the crewmate's hello and the starters
// of an empty chat, the skeleton while it loads, a message that is not sent, the log a screen reader hears, and the
// scroll that follows the bottom. Only the Tauri boundary (and the browser's ResizeObserver) is stubbed.
let gate: PromiseWithResolvers<unknown> | undefined;
const calls: string[] = [];
/** The prompts that reached hostd's `crewmate_task`. */
const sent: string[] = [];
/** What went with each of them. */
const attached = [];
const disk = {
	"/d/notes.csv": { kind: "file", size: 3, mtime: 1 },
	"/d/big.bin": { kind: "file", size: 6 << 20, mtime: 1 },
};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args?: { prompt?: string } }) => {
		calls.push(a.cmd);
		if (a.cmd === "fs_stat") return disk[a.args.path] ?? { kind: "dir", size: 0, mtime: 1 };
		if (a.cmd === "fs_read") return { data: btoa("a,b"), truncated: false };
		if (a.cmd === "crewmate_task") {
			attached.push(a.args.attachments);
			sent.push(a.args?.prompt ?? "");
			return gate ? gate.promise : Promise.reject(new Error("offline"));
		}
		return { tasks: [] };
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();
// A row enters with a Svelte transition; one removed mid-entry is cancelled, which happy-dom reports as unhandled.
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});

// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewChatView } = await import("../../../../test/CrewChatHarness.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { placeInLine, threadOrder } = await import("#lib/crew/side.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());

const mate = (extra = {}) => ({
	id: "c1",
	name: "Ada",
	// The role a reviewer button stores (English) and a project as hostd lists it: `{kind, url}`, no name.
	role: "Review every PR",
	agent: "omp",
	approval: "ask",
	state: "idle",
	queued: 0,
	project: { kind: "git", url: "https://github.com/codeatlasdev/atlas.git" },
	...extra,
});

let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	sent.length = 0;
	gate = undefined;
	crew.tasks = [];
	// A task focused from a Board card or the attention list holds the thread where it is; these tests start without one.
	crew.focusTask = null;
	// A failed read of another file's crewmate shows "Couldn't load the conversation" over the thread: these start with none.
	crew.tasksError = "";
	localStorage.clear();
	crew.runs.clear();
	crew.servers = [{ key: "", name: "Here", ok: true, crewmates: [mate()], paused: false }];
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "Here" };
});
afterEach(() => {
	done?.();
	done = undefined;
});

const settle = async () => (flushSync(), await tick());

function setup(props = {}, chat = new ChatState()) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(CrewChatView, {
			target,
			props: { tasks: [], crewmate: mate(), hostKey: "", chat, ...props },
		}),
	);
	done = () => (unmount(app), target.remove());
	return { target, chat };
}

const task = (id: string, state: string, extra = {}) => ({
	id,
	ts: 1_700_000_000_000,
	source: "desktop",
	prompt: `ask ${id}`,
	state,
	...extra,
});
const text = (el: Element) => el.textContent.replace(/\s+/g, " ");

describe("an empty thread", () => {
	// Live check of the recruit flow: "I work as Fix failing CI", and starters that never named the project because they
	// read `project.name`, which hostd does not send.
	test("the crewmate says hello in its own voice, names its job, and offers three ways to start for that job on its project", () => {
		const { target } = setup();
		expect(text(target)).toContain("Hi, I'm Ada.");
		expect(text(target)).toContain("My job: Review every PR");
		const chips = [...target.querySelectorAll(".starter")].map((b) => b.textContent);
		expect(chips).toEqual([
			"Review the newest pull request in atlas",
			"List the open pull requests in atlas that need a review",
			"Explain how atlas is laid out",
		]);
		expect(text(target)).not.toContain("No tasks yet");
	});

	test("a CI crewmate on a server folder is offered CI work on that folder", () => {
		const { target } = setup({
			crewmate: mate({ role: "Fix failing CI", project: { kind: "path", path: "/srv/demo-app" } }),
		});
		const chips = [...target.querySelectorAll(".starter")].map((b) => b.textContent);
		expect(chips).toEqual([
			"Look at the last failing CI run in demo-app",
			"Find flaky tests in demo-app",
			"Explain how demo-app is laid out",
		]);
	});

	test("without a project the starters ask the crewmate about itself; without a role the greeting does not name one", () => {
		const { target } = setup({ crewmate: mate({ project: undefined, role: "" }) });
		expect([...target.querySelectorAll(".starter")]).toHaveLength(3);
		expect(text(target)).not.toContain("atlas");
		expect(text(target)).not.toContain("My job");
		expect(text(target)).toContain("What should we start with?");
	});

	// A job in the person's own words ("Revisar os PRs do atlas") is the first thing to offer: it is what it is for.
	test("a crewmate with a job in its own words offers that job as its first task", () => {
		const { target } = setup({ crewmate: mate({ project: undefined, role: "Revisar os PRs do atlas" }) });
		const starters = [...target.querySelectorAll(".starter")].map(text);
		expect(starters[0]).toBe("Revisar os PRs do atlas");
		expect(starters).toHaveLength(3);
	});

	test("made from a chat, it says it knows it and offers to go on, never its instructions as a task", () => {
		const { target } = setup({ crewmate: mate({ role: "Answer in short sentences.", from_chat: "k1" }) });
		expect(text(target)).toContain("I know the conversation we had");
		expect(text(target)).not.toContain("Answer in short sentences.");
		expect(text(target.querySelector(".starter"))).toBe("Go on from where we stopped");
	});

	test("a press sends exactly those words as the first task, once, and the list is gone", async () => {
		gate = Promise.withResolvers();
		const { target, chat } = setup();
		const [, b] = target.querySelectorAll(".starter");
		b.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		b.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(sent).toEqual(["List the open pull requests in atlas that need a review"]);
		expect(chat.box.read().value).toBe("");
		expect(target.querySelector(".first-tasks")).toBeNull();
		expect(target.querySelector(".sent .bubble").textContent).toBe(
			"List the open pull requests in atlas that need a review",
		);
	});

	test("the message box is there from the start, and its cursor is in it", async () => {
		const { target } = setup();
		await until(() => target.querySelector("textarea") === document.activeElement);
		expect(sent).toEqual([]);
	});

	test("the starters never come back once the crewmate has a task, or a message on its way", async () => {
		const first = setup({ tasks: [task("t1", "done", { result: "ok" })] });
		expect(first.target.querySelector(".first-tasks")).toBeNull();
		done();
		const second = setup();
		gate = Promise.withResolvers();
		void second.chat.send("hi");
		await settle();
		expect(second.target.querySelector(".first-tasks")).toBeNull();
	});

	test("while it loads there is a skeleton, not a line of text, and no hello yet", () => {
		const { target } = setup({ loading: true });
		expect(target.querySelector("[aria-busy=true]")).not.toBeNull();
		expect(target.querySelector(".starter")).toBeNull();
		expect(text(target)).not.toContain("Hi, I'm");
	});
});

describe("a file for a crewmate", () => {
	const chip = (t) => [...t.querySelectorAll(".file .name")].map((n) => n.textContent);

	test("goes with its contents, by its name in the box and in the thread; a folder and one too large are refused before", async () => {
		crew.servers[0].filesCap = true;
		gate = Promise.withResolvers();
		attached.length = 0;
		const { target, chat } = setup();
		await until(() => chat.box);
		await chat.box.link(["/d/big.bin", "/d", "/d/notes.csv"]);
		await settle();
		expect(chip(target)).toEqual(["notes.csv"]);
		await chat.box.write("read it");
		target.querySelector('button[aria-label="Send"]').click();
		await until(() => attached.length);
		expect(attached[0]).toEqual([
			{ name: "notes.csv", mime: "application/octet-stream", data_b64: btoa("a,b") },
		]);
		await settle();
		expect(chip(target.querySelector(".sent"))).toEqual(["notes.csv"]);
	});

	test("is not taken by a server that only takes pictures, and no path is sent in its place", async () => {
		const { target, chat } = setup();
		await until(() => chat.box);
		await chat.box.link(["/d/notes.csv"]);
		await settle();
		expect(chip(target)).toEqual([]);
		expect(chat.box.read().value).toBe("");
	});
});

describe("a message on its way", () => {
	test("is the person's bubble at once, says it is sending, and the empty hello gives way to it", async () => {
		gate = Promise.withResolvers();
		const { target, chat } = setup();
		const sending = chat.send("fix the build");
		await settle();
		expect(target.querySelector(".sent .bubble").textContent).toBe("fix the build");
		expect(target.querySelector(".sent .state").dataset.state).toBe("sending");
		expect(target.querySelector(".starter")).toBeNull();
		gate.resolve({ task: { id: "t1", ts: 1, source: "desktop", prompt: "fix the build", state: "queued" } });
		await sending;
		await settle();
		expect(target.querySelector('.sent .state[data-state="sending"]')).toBeNull();
	});

	test("a failure stays in the thread as not sent, with the reason, Retry and Edit; Edit puts the words back in the box", async () => {
		const { target, chat } = setup();
		await chat.send("fix the build");
		await until(() => target.querySelector('.sent .state[data-state="failed"]'));
		const row = target.querySelector(".sent .state");
		expect(text(row)).toContain("offline");
		const [retry, edit] = [...row.querySelectorAll("button")];
		expect([retry.textContent.trim(), edit.textContent.trim()]).toEqual(["Retry", "Edit"]);
		edit.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await until(() => target.querySelector("textarea")?.value === "fix the build");
		expect(chat.pending).toEqual([]);
	});

	test("Retry sends it again, and the message says so until the task is there", async () => {
		const { target, chat } = setup();
		await chat.send("fix the build");
		await until(() => target.querySelector('.sent .state[data-state="failed"]'));
		gate = Promise.withResolvers();
		target.querySelector(".sent .state button").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(target.querySelector(".sent .state").dataset.state).toBe("sending");
		gate.resolve({ task: { id: "t1", ts: 1, source: "desktop", prompt: "fix the build", state: "queued" } });
		await until(() => chat.pending.length === 0);
	});
});

const until = async (cond: () => unknown) => {
	for (let i = 0; i < 200 && !cond(); i++) {
		await new Promise((r) => setTimeout(r, 0));
		flushSync();
	}
	expect(cond()).toBeTruthy();
};

describe("what a screen reader hears", () => {
	test("the thread is a log that does not read out text as it streams", () => {
		const { target } = setup({ tasks: [task("t1", "running")] });
		const log = target.querySelector("[role=log]");
		expect(log).not.toBeNull();
		expect(log.getAttribute("aria-live")).toBe("off");
	});

	test("a reply that settles is announced once, by the polite status line; a streaming one and the replies already there are not", async () => {
		const { target, chat } = setup();
		const status = () => text(target.querySelector(".sr[role=status]"));
		chat.onTasks([task("t0", "done", { result: "Old news" })], false);
		chat.onTasks(
			[task("t0", "done", { result: "Old news" }), task("t1", "running", { result: "partial te" })],
			false,
		);
		await settle();
		expect(status()).toBe("");
		chat.onTasks(
			[task("t0", "done", { result: "Old news" }), task("t1", "done", { result: "All **green**." })],
			false,
		);
		await settle();
		expect(status()).toBe("Ada replied: All green.");
		chat.onTasks([task("t0", "done", { result: "Old news" }), task("t1", "failed")], false);
		await settle();
		expect(status()).toBe("Ada replied: All green.");
	});
});

// A message sent to a busy crewmate: the screen said it "queues it, to be read next" although the crewmate answers at once,
// drew the queued message above the running one as if it were history, and said "Queued" three times for it.
describe("while the crewmate is busy", () => {
	const busy = (server = {}, over = {}) => {
		const crewmate = mate({ state: "working", running_task: { id: "run" }, ...over });
		crew.servers = [{ key: "", name: "Here", ok: true, crewmates: [crewmate], paused: false, ...server }];
		return crewmate;
	};
	const show = async (crewmate, tasks) => {
		crew.tasks = tasks;
		const { target } = setup({ crewmate, tasks });
		await settle();
		return target;
	};
	const hint = (target) => text(target.querySelector(".under"));
	const running = () => task("run", "running", { started_at: 1_700_000_000_000 });

	test("the line under the box says it answers now, where the server and the engine can", async () => {
		const target = await show(busy({ sideCap: true }), [running()]);
		expect(hint(target)).toContain("Ada answers now; new work waits its turn");
		expect(hint(target)).not.toContain("queues it");
	});

	test("an older server, or an engine that cannot answer beside its work, keeps the old words", async () => {
		expect(hint(await show(busy(), [running()]))).toContain("Enter puts it in the queue, after this answer");
		done?.();
		const codex = busy({ sideCap: true }, { agent: "codex", engine: { kind: "codex" } });
		expect(hint(await show(codex, [running()]))).toContain("Enter puts it in the queue, after this answer");
	});

	test("what waits is drawn under what runs", async () => {
		const target = await show(busy(), [task("first", "queued", { ts: 1_700_000_001_000 }), running()]);
		const said = text(target);
		expect(said.indexOf("ask run")).toBeGreaterThan(-1);
		expect(said.indexOf("ask run")).toBeLessThan(said.indexOf("ask first"));
	});

	test("what waits runs in the order it was sent, and each is counted from the front", () => {
		const waiting = [
			task("second", "queued", { ts: 1_700_000_002_000 }),
			running(),
			task("first", "queued", { ts: 1_700_000_001_000 }),
		];
		expect(threadOrder(waiting).map((t) => t.id)).toEqual(["run", "first", "second"]);
		expect(waiting.map((t) => placeInLine(t, waiting))).toEqual([2, 0, 1]);
	});

	test("a queued message says its place once", async () => {
		const target = await show(busy(), [running(), task("first", "queued", { ts: 1_700_000_001_000 })]);
		const said = text(target);
		expect(said.match(/Next in line/g)).toHaveLength(1);
		expect(said).not.toContain("Queued");
		expect(said).not.toContain("Waiting behind");
	});

	test("a message held for a reason says the reason, not a place", async () => {
		const target = await show(busy(), [
			task("held", "queued", {
				waiting_for: "server busy",
				stage: { code: "server_busy", since: 1_700_000_000 },
			}),
		]);
		expect(text(target)).not.toContain("in line");
		expect(text(target)).not.toContain("Queued, read next");
		expect(text(target)).toMatch(/server/i);
	});
});
