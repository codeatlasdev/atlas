// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Words typed in a card of the chat survive leaving the screen and coming back, and go once the card is answered.
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
// Imported after the mocks above are registered, which a static import would run before.
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "TextField");

const { flushSync, mount, unmount } = await import("svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { default: ApprovalPrompt } = await import("./ApprovalPrompt.svelte");
const { default: ChoiceOther } = await import("./ChoiceOther.svelte");

const shown = [];
afterEach(() => {
	while (shown.length) shown.pop()();
	crew.dispose();
});

/** Mount, and return how to leave the screen. */
function show(component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	let gone = false;
	const leave = () => {
		if (gone) return;
		gone = true;
		unmount(app);
		target.remove();
	};
	shown.push(leave);
	return { target, leave };
}
const type = (input, text) => {
	input.value = text;
	input.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};
const approval = (req) => ({ req, pane_key: "crew:c1:t1", tool_name: "Bash", tool_input: { command: "ls" } });

describe("an approval's note", () => {
	const card = (chat, req) =>
		show(ApprovalPrompt, { approval: approval(req), name: "Ana", onanswer: () => {}, hostKey: "", chat });
	const note = (c) => c.target.querySelector(".approval-note input");

	test("is still there after leaving, and belongs to its own request", () => {
		const chat = new ChatState();
		const first = card(chat, "r1");
		type(note(first), "use the other branch");
		first.leave();
		expect(note(card(chat, "r2")).value).toBe("");
		expect(note(card(chat, "r1")).value).toBe("use the other branch");
	});

	test("is dropped once the request is answered", async () => {
		const chat = new ChatState();
		const original = crew.approve;
		crew.approve = async () => {};
		try {
			const first = card(chat, "r1");
			type(note(first), "not like that");
			first.leave();
			await chat.approval("crew:c1:t1", "r1", { allow: false, scope: "once", comment: "not like that" });
			expect(note(card(chat, "r1")).value).toBe("");
		} finally {
			crew.approve = original;
		}
	});
});

test("the answer typed under Other is still open and typed after leaving", () => {
	const chat = new ChatState();
	const card = () =>
		show(ChoiceOther, {
			letter: "C",
			onsubmit: () => {},
			get draft() {
				return chat.cardDrafts["ask:a1"];
			},
			set draft(v) {
				chat.cardDrafts["ask:a1"] = v;
			},
		});
	const first = card();
	first.target.querySelector("button").click();
	flushSync();
	type(first.target.querySelector("input"), "MariaDB");
	first.leave();
	expect(card().target.querySelector("input")?.value).toBe("MariaDB");
});
