// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../test/setup.ts";
import { afterAll, describe, expect, test } from "bun:test";

// Over the real kit Dialog. A Chromium webview (WebView2) sends its own close request after an Escape keydown that
// nobody prevented: it closed the question and the dialog under it, and what was typed went with them. happy-dom has no
// close watcher, so the contract is what is tested: an Escape a modal took is `defaultPrevented`, any other is not.
// Imported after `useRealKit`, and not statically: what loads before it keeps the stand-in kit.
await (await import("../../test/uiKit.ts")).useRealKit("Dialog", "Button");
const { flushSync, mount, unmount } = await import("svelte");
const { ask, confirmDialog } = await import("#lib/stores/ask.svelte.ts");
const { default: AskDialog } = await import("#lib/components/AskDialog.svelte");

const escape = () => {
	const e = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
	(document.querySelector("dialog") ?? document.body).dispatchEvent(e);
	flushSync();
	return e;
};
const target = document.body.appendChild(document.createElement("div"));
const dialog = mount(AskDialog, { target });
afterAll(() => {
	unmount(dialog);
	target.remove();
});

describe("Escape and the native close request", () => {
	test("an Escape that answers a question is kept from the webview, one with nothing open is not", async () => {
		expect(escape().defaultPrevented).toBe(false);
		const answer = confirmDialog("Discard changes?");
		flushSync();
		expect(escape().defaultPrevented).toBe(true);
		expect(await answer).toBe(false);
		expect(ask.current).toBeNull();
	});
});
