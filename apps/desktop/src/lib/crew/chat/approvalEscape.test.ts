// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// AuditChat B8: Escape pressed in the approval note to stop typing denied the call (the key handler sits on the whole bubble).
// Escape out of the note only leaves the field; Escape elsewhere in the prompt is still the Deny key it says it is.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "TextField");

const { flushSync, mount, unmount } = await import("svelte");
const { default: ApprovalPrompt } = await import("./ApprovalPrompt.svelte");

let done: (() => void) | undefined;
afterEach(() => (done?.(), (done = undefined)));

function show(onanswer) {
	const target = document.createElement("div");
	document.body.append(target);
	const approval = { req: "r1", pane_key: "crew:c1:t1", tool_name: "Bash", tool_input: { command: "ls" } };
	const app = flushSync(() => mount(ApprovalPrompt, { target, props: { approval, name: "Pat", onanswer } }));
	done = () => (unmount(app), target.remove());
	return target;
}
const escape = (el) =>
	el.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));

describe("Escape in an approval prompt", () => {
	test("in the note never denies the call, and leaves the field", () => {
		const answers = [];
		const t = show((...a) => answers.push(a));
		const note = t.querySelector(".approval-note input");
		note.focus();
		expect(document.activeElement).toBe(note);
		escape(note);
		expect(answers).toEqual([]);
		expect(document.activeElement).not.toBe(note);
	});

	test("from a button of the prompt is still the Deny key", () => {
		const answers = [];
		const t = show((...a) => answers.push(a));
		escape(t.querySelector(".approval-btns button"));
		expect(answers).toHaveLength(1);
		expect(answers[0][2].allow).toBe(false);
	});
});
