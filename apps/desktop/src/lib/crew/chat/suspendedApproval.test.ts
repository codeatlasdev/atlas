// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import fx from "../../../../../../testdata/crew/crew_approval_suspended_codex.json" with { type: "json" };
import { tauriMock } from "../../../../test/tauri.ts";

// A call of a codex crewmate held for the owner with nothing running (R15, #1093), as hostd serializes it
// (`testdata/crew/crew_approval_suspended_codex.json`): the card on the task renders and offers only the cancel, and the
// prompt every client lists says nothing is running and answers through the held call, bound to its `action_hash`.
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
const { default: ApprovalPrompt } = await import("./ApprovalPrompt.svelte");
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
const button = (t: Element, text: string) =>
	[...t.querySelectorAll("button")].find((b) => b.textContent.trim() === text);

function show(component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	done = () => (unmount(app), target.remove());
	return target;
}

describe("a suspended approval of a codex crewmate", () => {
	test("the task card names the call and says nothing runs, and offers only the cancel", async () => {
		const target = show(TaskActionCard, {
			action: fx.task.action,
			taskId: fx.task.id,
			crewmateId: "crewmate-working",
			crewmateName: "Ana",
			hostKey: "",
			attachments: [],
			chat: new ChatState(),
		});
		await settle();
		expect(target.textContent).toContain("Waiting for your approval to run Bash");
		expect(target.textContent).toContain("Nothing is running");
		expect([...target.querySelectorAll("button")].map((b) => b.textContent.trim())).toEqual(["Cancel task"]);
	});

	test("the prompt says the agent is not running and Allow answers the held call with its hash", async () => {
		const answers: unknown[][] = [];
		const target = show(ApprovalPrompt, {
			approval: fx.pending,
			name: "Ana",
			chat: new ChatState(),
			hostKey: "",
			answered: undefined,
			onanswer: (...a) => answers.push(a),
		});
		await settle();
		expect(target.textContent).toContain("rm build/old.log");
		expect(target.textContent).toContain("The agent is not running while this waits");
		button(target, "Allow once").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(answers).toEqual([
			[
				fx.pending.pane_key,
				fx.pending.req,
				{ allow: true, scope: "once", actionHash: fx.pending.action_hash },
			],
		]);
		expect(calls.filter((c) => c.cmd === "agent_approve")).toHaveLength(0);
	});

	test("Deny answers the same call as a deny", async () => {
		const answers: unknown[][] = [];
		const target = show(ApprovalPrompt, {
			approval: fx.pending,
			name: "Ana",
			chat: new ChatState(),
			hostKey: "",
			answered: undefined,
			onanswer: (...a) => answers.push(a),
		});
		await settle();
		button(target, "Deny").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(answers[0][2]).toMatchObject({ allow: false, actionHash: fx.pending.action_hash });
	});
});
