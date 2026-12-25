// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// #667: the Cancel button of an agent's question did nothing and the conversation stayed stuck. The real `TaskActionCard`
// and `chat.svelte.ts`, with only the Tauri boundary stubbed to record the commands.
const action = { kind: "input", label: "Which domain?", reason: "" };

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: TaskActionCard } = await import("./TaskActionCard.svelte");
const { ChatState } = await import("./chat.svelte.ts");

let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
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

function setup() {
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
				chat: new ChatState(),
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return target;
}

describe("the card of an agent's question", () => {
	test("Cancel cancels the task through crewmate_cancel", async () => {
		const target = setup();
		await settle();
		const cancel = [...target.querySelectorAll("button")].find((b) => b.textContent.trim() === "Cancel");
		cancel.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		const sent = calls.find((c) => c.cmd === "crewmate_cancel");
		expect(sent.args).toMatchObject({ id: "crewmate-working", task: "task-1" });
	});
});
