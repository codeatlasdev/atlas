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
const { default: ChoiceOther } = await import("./ChoiceOther.svelte");

const shown = [];
afterEach(() => {
	while (shown.length) shown.pop()();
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
