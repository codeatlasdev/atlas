// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
// Dynamic imports on purpose: the Svelte loader in test/setup.ts must be registered before app modules load.
import { until } from "../../../test/until.ts";

// The chat view as a person meets it: what the message box says it is for. A newest running task that has a live
// ask (`task.ask`) with free text accepted makes it "Type your answer"; once answered the plain prompt comes back.
// A server offline disables the box. Real view, thread, store and chat state; the Tauri boundary is stubbed.
/** What a reload of the tasks answers (the answered task, settled). */
let reloaded: unknown[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	// crewmate_tasks must return a valid shape so loadTasks (called after crewmateAnswer) can clear the task list.
	invoke: async (_cmd: string, a?: { cmd?: string }) =>
		a?.cmd === "crewmate_tasks" ? { tasks: reloaded } : {},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();
// A task message enters with a Svelte transition (Web Animations); one removed mid-entry is cancelled, and happy-dom
// rejects its `finished` with an unhandled AbortError. Like the other crew view tests, animations here are inert.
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
const { default: CrewmateView } = await import("./CrewmateView.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const mate = {
	id: "c1",
	name: "Ada",
	role: "reviewer",
	agent: "omp",
	approval: "ask",
	state: "idle",
	queued: 0,
};

/** A running task whose crewmate is blocked on a live ask that accepts typed answers. */
const liveAsking = {
	id: "t1",
	ts: 1_700_000_000_000,
	source: "desktop",
	prompt: "pick a deploy target",
	state: "running",
	ask: {
		id: "ask-1",
		question: "Which environment?",
		options: [{ key: "stg", title: "Staging" }],
		allow_text: true,
	},
};

let done: (() => void) | undefined;
let asks = 0;
beforeEach(() => {
	// A draft an earlier test typed is the person's: it would bring the message box.
	localStorage.clear();
	// What was answered is remembered for the app's life, by the question's id.
	liveAsking.ask.id = `ask-${++asks}`;
	crew.servers = [{ key: "", name: "Here", ok: true, crewmates: [mate], paused: false }];
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "Here" };
	crew.tasks = [liveAsking];
	crew.tasksLoading = false;
	reloaded = [];
});
afterEach(() => {
	done?.();
	done = undefined;
});

const type = (box, value) => {
	box.value = value;
	box.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};

async function open() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(CrewmateView, { target }));
	done = () => (unmount(app), target.remove());
	await until(
		() => target.querySelector('[aria-label="Which environment?"] button'),
		"the thread and its live ask card",
	);
	return { target, box: target.querySelector("textarea") as HTMLTextAreaElement };
}

describe("the message box next to a live question", () => {
	test("hints to type an answer while the crewmate is blocked on a live ask that takes free text", async () => {
		const { box } = await open();
		expect(box.placeholder).toBe("Type your answer to the question above");
	});

	test("goes back to the plain prompt once the crewmate has an answer (task reloaded without the ask)", async () => {
		const { target, box } = await open();
		target
			.querySelector('[aria-label="Which environment?"] button')
			.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		// crewmateAnswer fires loadTasks, which reads the task back settled: no live ask any more.
		reloaded = [{ ...liveAsking, state: "done", ask: undefined, result: "ok" }];
		await until(() => box.placeholder === "Message Ada…", "placeholder reverted to plain");
		expect(box.placeholder).toBe("Message Ada…");
	});

	test("plain prompt shown when the same task has allow_text false (typing is not the answer path)", async () => {
		crew.tasks = [{ ...liveAsking, ask: { ...liveAsking.ask, allow_text: false } }];
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(CrewmateView, { target }));
		done = () => (unmount(app), target.remove());
		await until(
			() => target.querySelector('[aria-label="Which environment?"] button'),
			"the thread and its live ask card",
		);
		const box = target.querySelector("textarea") as HTMLTextAreaElement;
		expect(box.placeholder).toBe("Message Ada…");
	});
});

describe("an offline server", () => {
	test("disables the box and says why in it", async () => {
		crew.servers = [{ ...crew.servers[0], ok: false }];
		const { target } = await open();
		await until(() => target.querySelector(".blocked"), "why nothing can be sent");
		expect(target.querySelector(".blocked").textContent).toContain("Here is offline");
		type(target.querySelector("textarea"), "go");
		expect(target.querySelector('button[aria-label="Send"]').getAttribute("aria-disabled")).toBe("true");
	});
});

// The first-task card is a choice: a box under it said "type here" next to a list made for clicking. The box comes
// when the person says they will type (Other…).
describe("a crewmate with no conversation yet", () => {
	async function openEmpty() {
		crew.tasks = [];
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(CrewmateView, { target }));
		done = () => (unmount(app), target.remove());
		await until(() => target.querySelector(".first-tasks .ask-card"), "the first-task card");
		return target;
	}

	test("shows its first tasks with no message box; Other… brings the box with the cursor in it", async () => {
		const target = await openEmpty();
		expect(target.querySelector("textarea")).toBeNull();
		const options = target.querySelectorAll(".first-tasks .ask-option");
		options[options.length - 1].dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await until(() => target.querySelector("textarea"), "the message box");
		await until(() => document.activeElement === target.querySelector("textarea"), "the cursor in the box");
	});
});

describe("a server that is being updated", () => {
	afterEach(() => crew.dispose());

	// #1245: a message sent then is held for the server, so the box must take it (it was disabled, "… is offline").
	test("still takes a message; a server that is only offline does not", async () => {
		const key = "ssh:atlas-crew@box";
		crew.servers = [{ key, name: "box", ok: false, conn: "unreachable", crewmates: [mate], paused: false }];
		crew.selected = { hostKey: key, crewmateId: "c1", hostName: "box" };
		// A crewmate with history: a new one shows the first tasks instead of the box.
		crew.tasks = [{ ...liveAsking, state: "done", ask: undefined, result: "ok" }];
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(CrewmateView, { target }));
		done = () => (unmount(app), target.remove());
		await until(() => target.querySelector("textarea"), "the message box");
		const box = target.querySelector("textarea") as HTMLTextAreaElement;
		expect(target.querySelector(".blocked")).not.toBeNull();
		await crew["onHostEvent"]({ ev: "hostd_upgrading", host: key, wait_s: 120 });
		flushSync();
		expect(target.querySelector(".blocked")).toBeNull();
		expect(box.placeholder).toBe("Message Ada…");
	});
});

// Flow audit, row 2: the draft lived in a `ChatState` that died with the view, so opening the Board, the profile or
// settings and coming back lost the typed text.
describe("leaving the chat and coming back", () => {
	test("keeps what was typed", async () => {
		const first = await open();
		first.box.value = "a long message, not sent yet";
		first.box.dispatchEvent(new Event("input", { bubbles: true }));
		flushSync();
		done();
		const second = await open();
		expect(second.box.value).toBe("a long message, not sent yet");
		second.box.value = "";
		second.box.dispatchEvent(new Event("input", { bubbles: true }));
	});

	test("what was typed to one crewmate never shows, or goes, in another's chat", async () => {
		const other = { ...mate, id: "c2", name: "Bea" };
		crew.servers = [{ ...crew.servers[0], crewmates: [mate, other] }];
		const view = await open();
		type(view.box, "deploy to prod");
		const boxOf = (name) => () => view.target.querySelector(`textarea[placeholder="Message ${name}…"]`);
		crew.selected = { hostKey: "", crewmateId: "c2", hostName: "Here" };
		crew.tasks = [{ ...liveAsking, state: "done", ask: undefined, result: "ok" }];
		await until(boxOf("Bea"), "the other crewmate's box");
		expect(boxOf("Bea")().value).toBe("");
		crew.selected = { hostKey: "", crewmateId: "c1", hostName: "Here" };
		await until(boxOf("Ada"), "the first crewmate's box");
		expect(boxOf("Ada")().value).toBe("deploy to prod");
		type(boxOf("Ada")(), "");
	});
});
