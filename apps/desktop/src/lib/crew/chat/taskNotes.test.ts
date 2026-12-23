// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fixture from "../../../../../../testdata/crew/crewmate_task_delivery.json" with { type: "json" };

// Deliveries, causes and needs (#1221, #1229, #1233) against the real component. Only the Tauri boundary is stubbed and
// recorded; the tasks are `crewmate_task_delivery.json`, hostd's own serialization.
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

// Loaded after the mocks above are registered: a static import would bind the real Tauri modules first.
const { flushSync, mount, unmount } = await import("svelte");
const { default: TaskNotes } = await import("./TaskNotes.svelte");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	calls.length = 0;
});
function show(task) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(TaskNotes, { target, props: { task, crewmate: { id: "c1", name: "Ana" }, hostKey: "" } }),
	);
	done = () => (unmount(app), target.remove());
	return target;
}
const click = (root, label) =>
	[...root.querySelectorAll("button")].find((b) => b.textContent.trim() === label).click();

describe("what hostd knows about a task", () => {
	test("a failed scheduled run says why, where, and whether the message arrived", () => {
		const t = show(fixture.failed);
		const text = t.textContent.replace(/\s+/g, " ");
		expect(text).toContain("It hit the 30 minute limit.");
		expect(text).toContain("Stopped at: Update the changelog (3 of 5)");
		expect(text).toContain("Telegram: not delivered (the bot is blocked)");
		expect(text).toContain("Push: not sent (no phone registered)");
		click(t, "Send again");
		expect(calls).toEqual([{ cmd: "crewmate_notify_again", args: { id: "c1", task: "task-ended-1" } }]);
	});

	test("a tool that keeps being refused is one card the owner answers", () => {
		const t = show(fixture.needs);
		expect(t.querySelectorAll("[data-task-need]").length).toBe(1);
		expect(t.textContent).toContain("Ana needs a sign-in to linear to use mcp__linear__list_issues.");
		click(t, "Go on without it");
		expect(calls).toEqual([
			{ cmd: "crew_task_unblock", args: { id: "c1", task: "task-needs-1", skip: true } },
		]);
	});

	test("a quiet run says that nobody is told", () => {
		const t = show({ id: "t", state: "done", outcome: "quiet" });
		expect(t.textContent.trim()).toBe("Quiet run: nobody is told");
	});

	test("a task with none of it draws nothing", () => {
		const t = show({ id: "t", state: "done" });
		expect(t.textContent.trim()).toBe("");
	});
});
