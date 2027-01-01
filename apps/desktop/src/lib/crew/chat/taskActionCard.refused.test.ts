// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// A second answer to a card is refused by hostd ("this task is not waiting for an answer", #1119). The text is the one
// the real hostd sent for it (`testdata/crew/crew_action_answer_refused.json`, written by crates/atlas-host's
// `a_second_answer_while_the_runner_has_not_taken_the_first_is_refused`), the card is the real `choose` action
// (`task_actions.json`); only the Tauri boundary is stubbed. What the owner sees: the refusal said, the card still
// there, until the task itself moves on.
const testdata = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../../testdata/crew", name), "utf8"));
const refusal = testdata("crew_action_answer_refused.json");
const action = testdata("task_actions.json").find((a) => a.kind === "choose");

let refuse = true;
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	// A host_call that hostd refuses rejects with its text, as a bare string.
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd === "crewmate_action_answer" && refuse) throw refusal.error;
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: TaskActionCard } = await import("./TaskActionCard.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { cardView } = await import("./taskView.ts");

let toasts = [];
toast.error = (message) => toasts.push(message);
let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	toasts = [];
	refuse = true;
});
afterEach(() => {
	done?.();
	done = undefined;
});

const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

function setup(chat) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(TaskActionCard, {
			target,
			props: {
				action,
				taskId: "task-1",
				crewmateId: "crewmate-working",
				crewmateName: "Ana",
				hostKey: "",
				attachments: [],
				chat,
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return target;
}

const option = (t: Element, text: string) =>
	[...t.querySelectorAll("[data-card] li > button")].find((b) => b.textContent.includes(text));

describe("a card answered a second time", () => {
	test("the refusal is hostd's own sentence, and it is in the fixture the real hostd wrote", () => {
		expect(refusal.ok).toBe(false);
		expect(refusal.error).toContain("not waiting for an answer");
	});

	test("the owner is told what hostd said, and the card stays answerable", async () => {
		const chat = new ChatState();
		const target = setup(chat);
		await settle();
		option(target, "production").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();

		expect(calls.filter((c) => c.cmd === "crewmate_action_answer")).toHaveLength(1);
		expect(toasts).toEqual([refusal.error]);
		// Nothing was recorded as answered: the card is still the live one and its options are not locked.
		expect(chat.answeredActions).toEqual({});
		expect(cardView({ id: "task-1", state: "waiting_action", action }, chat.answeredActions).live).toBe(true);
		expect(target.textContent).toContain(action.question);
		expect(option(target, "production").disabled).toBe(false);
	});

	test("the card goes when the task moves on, not when the refusal comes", async () => {
		const chat = new ChatState();
		const target = setup(chat);
		await settle();
		option(target, "staging").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		const waiting = { id: "task-1", state: "waiting_action", action };
		expect(cardView(waiting, chat.answeredActions).live).toBe(true);

		// The task update of the first answer (the one that won): the card is past, and shows that answer.
		const moved = { id: "task-1", state: "running", action: null, answer: "production" };
		expect(cardView(moved, chat.answeredActions)).toEqual({ live: false, pick: "production" });
	});

	test("an accepted answer, unlike a refused one, hides the card at once", async () => {
		refuse = false;
		const chat = new ChatState();
		const target = setup(chat);
		await settle();
		option(target, "staging").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(toasts).toEqual([]);
		expect(chat.answeredActions).toEqual({ "task-1": "staging" });
		expect(cardView({ id: "task-1", state: "waiting_action", action }, chat.answeredActions).live).toBe(
			false,
		);
	});
});
