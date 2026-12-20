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
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args?: { prompt?: string } }) => {
		calls.push(a.cmd);
		if (a.cmd === "crewmate_task") {
			sent.push(a.args?.prompt ?? "");
			return gate ? gate.promise : Promise.reject(new Error("offline"));
		}
		return { tasks: [] };
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ChatThread } = await import("./ChatThread.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());

// The browser's observer, driven by hand: a test says when the content grew.
const real = globalThis.ResizeObserver;
const observers: (() => void)[] = [];
globalThis.ResizeObserver = class {
	constructor(cb: () => void) {
		observers.push(cb);
	}
	observe() {}
	disconnect() {}
};
afterAll(() => (globalThis.ResizeObserver = real));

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
	observers.length = 0;
	gate = undefined;
	crew.tasks = [];
	// A task focused from a Board card or the attention list holds the thread where it is; these tests start without one.
	crew.focusTask = null;
	// A failed read of another file's crewmate shows "Couldn't load the conversation" over the thread: these start with none.
	crew.tasksError = "";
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
	target.className = "chat-col";
	document.body.append(target);
	const app = flushSync(() =>
		mount(ChatThread, {
			target,
			props: {
				tasks: [],
				loading: false,
				crewmate: mate(),
				hostKey: "",
				chat,
				unreadIdx: -1,
				now: 0,
				onterminal() {},
				...props,
			},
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
		const chips = [...target.querySelectorAll(".starter .ask-opt-title")].map((b) => b.textContent);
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
		const chips = [...target.querySelectorAll(".starter .ask-opt-title")].map((b) => b.textContent);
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
		const starters = [...target.querySelectorAll(".starter")].map((b) =>
			text(b.querySelector(".ask-opt-title")),
		);
		expect(starters[0]).toBe("Revisar os PRs do atlas");
		expect(starters).toHaveLength(3);
	});

	test("the hello is the crewmate's own bubble, and the starters are a lettered card ending in Other…", () => {
		const { target } = setup();
		const hello = target.querySelector(".msg-in .bubble.in");
		expect(text(hello)).toContain("Hi, I'm Ada.");
		expect(text(hello)).toContain("My job: Review every PR");
		const card = target.querySelector(".ask-card");
		expect(card.getAttribute("aria-label")).toBe("Ways to start");
		expect([...card.querySelectorAll(".ask-key")].map((k) => k.textContent)).toEqual(["A", "B", "C", "D"]);
		expect(text(card.querySelector(".ask-option:last-of-type"))).toContain("Other");
	});

	test("picking B sends exactly B's words as the first task, once, and the card is gone", async () => {
		gate = Promise.withResolvers();
		const { target, chat } = setup();
		const [, b] = target.querySelectorAll(".starter");
		b.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		b.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(sent).toEqual(["List the open pull requests in atlas that need a review"]);
		expect(chat.prompt).toBe("");
		expect(target.querySelector(".ask-card")).toBeNull();
		expect(target.querySelector(".pending-send .bubble").textContent).toBe(
			"List the open pull requests in atlas that need a review",
		);
	});

	test("a draft already typed stays in the box when a starter is picked", async () => {
		gate = Promise.withResolvers();
		const { target, chat } = setup();
		chat.prompt = "something else";
		target.querySelector(".starter").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(sent).toEqual(["Review the newest pull request in atlas"]);
		expect(chat.prompt).toBe("something else");
	});

	test("Other… puts the cursor in the message box and sends nothing", async () => {
		const { target, chat } = setup();
		const box = document.createElement("textarea");
		box.dataset.composer = "task";
		target.append(box);
		const other = target.querySelector(".ask-card .ask-option:last-of-type");
		other.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(document.activeElement).toBe(box);
		expect(sent).toEqual([]);
		expect(chat.prompt).toBe("");
		expect(target.querySelector(".ask-card")).not.toBeNull();
	});

	test("the card never comes back once the crewmate has a task, or a message on its way", async () => {
		const first = setup({ tasks: [task("t1", "done", { result: "ok" })] });
		expect(first.target.querySelector(".ask-card")).toBeNull();
		done();
		const second = setup();
		second.chat.prompt = "hi";
		gate = Promise.withResolvers();
		void second.chat.send();
		await settle();
		expect(second.target.querySelector(".ask-card")).toBeNull();
	});

	test("B on the keyboard picks B, but not while a draft is in the box or a field has the focus", async () => {
		gate = Promise.withResolvers();
		const { target, chat } = setup();
		const press = (key: string, on: EventTarget = document.body) =>
			on.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
		chat.prompt = "typing b";
		press("b");
		const field = document.createElement("input");
		target.append(field);
		chat.prompt = "";
		press("b", field);
		press("x");
		await settle();
		expect(sent).toEqual([]);
		press("b");
		await settle();
		expect(sent).toEqual(["List the open pull requests in atlas that need a review"]);
	});

	test("while it loads there is a skeleton, not a line of text, and no hello yet", () => {
		const { target } = setup({ loading: true });
		expect(target.querySelector("[aria-busy=true]")).not.toBeNull();
		expect(target.querySelector(".starter")).toBeNull();
		expect(text(target)).not.toContain("Hi, I'm");
	});
});

describe("a message on its way", () => {
	test("is the person's bubble at once with a quiet sending state, and the empty hello gives way to it", async () => {
		gate = Promise.withResolvers();
		const { target, chat } = setup();
		chat.prompt = "fix the build";
		const sent = chat.send();
		await settle();
		const bubble = target.querySelector(".pending-send .bubble");
		expect(bubble.textContent).toBe("fix the build");
		expect(bubble.classList.contains("sending")).toBe(true);
		expect(target.querySelector(".starter")).toBeNull();
		expect(text(target)).not.toContain("Not sent");
		gate.resolve({ task: { id: "t1", ts: 1, source: "desktop", prompt: "fix the build", state: "queued" } });
		await sent;
		await settle();
		expect(target.querySelector(".pending-send")).toBeNull();
	});

	test("a failure stays in the thread as Not sent, with Retry and Edit; Edit puts the words back in the box", async () => {
		const { target, chat } = setup();
		chat.prompt = "fix the build";
		await chat.send();
		await settle();
		const row = target.querySelector(".pending-send");
		expect(text(row)).toContain("Not sent");
		expect(text(row)).toContain("offline");
		const [retry, edit] = [...row.querySelectorAll("button")];
		expect([retry.textContent.trim(), edit.textContent.trim()]).toEqual(["Retry", "Edit"]);
		edit.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(chat.prompt).toBe("fix the build");
		expect(target.querySelector(".pending-send")).toBeNull();
	});

	test("Retry sends it again and the bubble is gone once the task is there", async () => {
		const { target, chat } = setup();
		chat.prompt = "fix the build";
		await chat.send();
		await settle();
		gate = Promise.withResolvers();
		target.querySelector(".pending-send button").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(target.querySelector(".pending-send").dataset.pending).toBe("sending");
		gate.resolve({ task: { id: "t1", ts: 1, source: "desktop", prompt: "fix the build", state: "queued" } });
		await until(() => !target.querySelector(".pending-send"));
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
		const { target } = setup();
		const log = target.querySelector("[role=log]");
		expect(log).not.toBeNull();
		expect(log.getAttribute("aria-live")).toBe("off");
	});

	test("a reply that settles is announced once, by the polite status line; a streaming one and the replies already there are not", async () => {
		const { target, chat } = setup();
		const status = () => text(target.querySelector(".sr-only"));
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

describe("following the bottom", () => {
	const metrics = (el: HTMLElement, scrollHeight: number) => {
		Object.defineProperty(el, "scrollHeight", { value: scrollHeight, configurable: true });
		Object.defineProperty(el, "clientHeight", { value: 400, configurable: true });
	};

	test("content that grows while the person is at the bottom keeps them there", () => {
		const { chat } = setup({ tasks: [task("t1", "running")] });
		metrics(chat.threadEl, 900);
		chat.atBottom = true;
		for (const grew of observers) grew();
		expect(chat.threadEl.scrollTop).toBe(900);
	});

	test("content that grows while the person has scrolled up to read leaves them where they are", () => {
		const { chat } = setup({ tasks: [task("t1", "running")] });
		metrics(chat.threadEl, 900);
		chat.threadEl.scrollTop = 120;
		chat.atBottom = false;
		for (const grew of observers) grew();
		expect(chat.threadEl.scrollTop).toBe(120);
	});

	test("sending scrolls to the new message even from far up the thread", async () => {
		gate = Promise.withResolvers();
		const { chat } = setup({ tasks: [task("t1", "done", { result: "ok" })] });
		metrics(chat.threadEl, 1000);
		chat.threadEl.scrollTop = 50;
		chat.atBottom = false;
		chat.jumpVisible = true;
		chat.prompt = "one more thing";
		void chat.send();
		await settle();
		expect(chat.threadEl.scrollTop).toBe(1000);
		expect(chat.atBottom).toBe(true);
		expect(chat.jumpVisible).toBe(false);
		gate.resolve({});
	});
});
