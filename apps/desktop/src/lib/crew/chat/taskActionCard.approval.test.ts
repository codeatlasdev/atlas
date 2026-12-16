// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// The card of a suspended tool call (#712) as a client gets it: the real Rust serializer's view, which has no engine session
// and no tree state (`testdata/crew/crew_approval_suspended.json`, from a real hostd). The real `TaskActionCard` and
// `chat.svelte.ts`, with only the Tauri boundary stubbed to record the commands.
const action = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/crew_approval_suspended.json"), "utf8"),
);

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

describe("the approval card of a suspended call", () => {
	test("the client's view has what it renders and none of what only hostd resumes with", () => {
		expect(action.kind).toBe("approval");
		expect(action.tool).toBe("Bash");
		expect(action.tool_input.command).toBeString();
		expect(action.action_hash).toBeString();
		expect(action).not.toHaveProperty("session");
		expect(action).not.toHaveProperty("tree");
	});

	test("it names the tool, and cancelling the task goes through crewmate_cancel", async () => {
		const target = setup();
		await settle();
		expect(target.textContent).toContain("Waiting for your approval to run Bash");
		const cancel = [...target.querySelectorAll("button")].find((b) => b.textContent.trim() === "Cancel task");
		cancel.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		const sent = calls.find((c) => c.cmd === "crewmate_cancel");
		expect(sent.args).toMatchObject({ id: "crewmate-working", task: "task-1" });
	});
});
