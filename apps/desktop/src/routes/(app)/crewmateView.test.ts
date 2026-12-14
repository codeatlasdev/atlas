// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The chat view as a person meets it: what the message box says it is for. A newest task that holds a question makes
// it "Type your answer"; dismissing the question (or answering it) puts the plain prompt back, and a server that is
// offline says so in the box that cannot be typed in. Real view, thread, store and chat state; the Tauri boundary
// answers every host call with an empty object.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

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
const asked = {
	id: "t1",
	ts: 1_700_000_000_000,
	source: "desktop",
	prompt: "which one?",
	state: "done",
	result: JSON.stringify({
		ask: { id: "q", question: "Which one?", options: [{ key: "a", title: "Alpha" }] },
	}),
};

let done: (() => void) | undefined;
beforeEach(() => {
	crew.servers = [{ key: "", name: "Here", ok: true, crewmates: [mate], paused: false }];
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "Here" };
	crew.tasks = [asked];
	crew.tasksLoading = false;
});
afterEach(() => {
	done?.();
	done = undefined;
});

const until = async (cond: () => unknown, what: string) => {
	for (let i = 0; i < 300 && !cond(); i++) {
		await new Promise((r) => setTimeout(r, 0));
		flushSync();
	}
	if (!cond()) throw new Error(`never happened: ${what}`);
};

async function open() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(CrewmateView, { target }));
	done = () => (unmount(app), target.remove());
	await until(() => target.querySelector(".ask-option"), "the thread and its ask card");
	return { target, box: target.querySelector("textarea") as HTMLTextAreaElement };
}

describe("the message box next to a question", () => {
	test("asks for the answer while the newest task holds a question", async () => {
		const { box } = await open();
		expect(box.placeholder).toBe("Type your answer or talk about something else");
	});

	test("goes back to the plain prompt once the question is dismissed", async () => {
		const { target, box } = await open();
		target.querySelector(".ask-dismiss").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await tick();
		expect(box.placeholder).toBe("Message Ada…");
	});

	test("goes back to the plain prompt the moment an answer is on its way", async () => {
		const { target, box } = await open();
		target.querySelector(".ask-option").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await tick();
		expect(box.placeholder).toBe("Message Ada…");
	});
});

describe("an offline server", () => {
	test("disables the box and says why in it", async () => {
		crew.servers = [{ ...crew.servers[0], ok: false }];
		const { box } = await open();
		expect(box.disabled).toBe(true);
		expect(box.placeholder).toBe("Here is offline");
	});
});
