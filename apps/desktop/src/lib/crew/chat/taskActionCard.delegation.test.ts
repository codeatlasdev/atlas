// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// The card of a delegation the owner has not answered (#694): the real `TaskActionCard` and `chat.svelte.ts`, with only the Tauri boundary stubbed to record the
// commands. The action is the real Rust `TaskAction` (`apps/mobile/test/fixtures/task_actions.json`).
const actions = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../mobile/test/fixtures/task_actions.json"), "utf8"),
);
const action = actions.find((a) => a.kind === "delegation");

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

const button = (t: Element, text: string) =>
	[...t.querySelectorAll("button")].find((b) => b.textContent.trim() === text);

describe("the delegation card", () => {
	test("says who asked whom and shows the request as quoted data", async () => {
		const target = setup();
		await settle();
		expect(target.textContent).toContain("Builder asked Ana to do something");
		expect(target.querySelector("blockquote").textContent).toBe(action.objective);
	});

	test("shows the context and the paths the recipient will read, under an expandable line that counts them", async () => {
		const target = setup();
		await settle();
		const more = target.querySelector("details");
		expect(more.querySelector("summary").textContent.trim()).toBe(
			`Context: ${action.context_chars} characters, ${action.paths.length} paths`,
		);
		expect(more.querySelector("blockquote").textContent).toBe(action.context);
		expect([...more.querySelectorAll("li")].map((l) => l.textContent)).toEqual(action.paths);
	});

	test("Allow and Deny answer with the words hostd takes", async () => {
		for (const [text, value] of [
			["Allow", "allow"],
			["Deny", "deny"],
		]) {
			calls.length = 0;
			const target = setup();
			await settle();
			button(target, text).dispatchEvent(new MouseEvent("click", { bubbles: true }));
			await settle();
			const answer = calls.find((c) => c.cmd === "crewmate_action_answer");
			expect(answer.args).toMatchObject({ id: "crewmate-working", task: "task-1", value });
			done?.();
			done = undefined;
		}
	});
});
