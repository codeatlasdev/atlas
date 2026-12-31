// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Escape on "Invite someone" with words typed asks before they go: the real dialog, only the Tauri boundary faked.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd, a) => (a?.cmd === "member_list" ? { roles: [] } : { caps: [] }),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Dialog", "Button", "TextField", "TextArea");

const { flushSync, mount, unmount } = await import("svelte");
const { default: InviteDialog } = await import("./InviteDialog.svelte");
const { ask } = await import("#lib/stores/ask.svelte.ts");

let done: (() => void) | undefined;
afterEach(() => {
	ask.current?.resolve(false);
	ask.current = null;
	done?.();
});

function opened() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(InviteDialog, { target, props: { open: true, server: "ssh:me@box" } }));
	done = () => (unmount(app), target.remove());
	return document.querySelector("dialog");
}
const write = (field: HTMLInputElement | HTMLTextAreaElement, words: string) => {
	field.value = words;
	field.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};
const leave = (dialog: HTMLElement) => {
	dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
	flushSync();
};

test("a note alone is asked about before it goes", () => {
	const dialog = opened();
	write(dialog.querySelector("textarea"), "Start with the cart");
	leave(dialog);
	expect(ask.current).not.toBeNull();
	expect(dialog.querySelector("textarea").value).toBe("Start with the cart");
});

test("with nothing typed it closes at once", () => {
	leave(opened());
	expect(ask.current).toBeNull();
});
