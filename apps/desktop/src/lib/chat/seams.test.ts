// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** What the crew and project places hang on the shared chat: rows around a turn, and the message box's handles. */
import "../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { viewTurn } from "./view.ts";

const { flushSync, mount, unmount } = await import("svelte");
const { default: Composer } = await import("./Composer.svelte");
const { default: ModelPicker } = await import("./ModelPicker.svelte");
const { IS_MAC } = await import("#lib/keys.ts");
const { default: DraftHarness } = await import("./test/DraftHarness.svelte");

let done;
afterEach(() => {
	done?.();
	done = undefined;
	localStorage.clear();
	document.body.innerHTML = "";
});

function composer(props) {
	const view = mount(Composer, {
		target: document.body,
		props: { draftKey: "k", onsend: () => {}, ...props },
	});
	done = () => unmount(view);
	flushSync();
	return { view, box: document.querySelector("textarea") };
}
const key = (box, name) => {
	const e = new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true });
	box.dispatchEvent(e);
	flushSync();
	return e;
};
const type = (box, value) => {
	box.value = value;
	box.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};

describe("a turn's seams", () => {
	test("the place's rows stand before the message and after the last block", () => {
		const v = viewTurn(undefined, {
			id: "t",
			phase: "done",
			sent: { text: "a" },
			reply: "b",
			before: true,
			after: true,
		});
		expect(v.blocks.map((b) => b.kind)).toEqual(["before", "sent", "message", "after"]);
	});

	test("a place with no phase events says what it waits on", () => {
		const v = viewTurn(undefined, { id: "t", phase: "waiting", waiting: "card" });
		expect(v.live).toEqual({ kind: "needs", what: "card" });
	});
});

describe("the message box's handles", () => {
	test("what was sent does not come back when the place rebuilds the box's props", async () => {
		const view = mount(DraftHarness, { target: document.body });
		done = () => unmount(view);
		flushSync();
		const box = document.querySelector("textarea");
		type(box, "hello");
		key(box, "Enter");
		await new Promise((r) => setTimeout(r, 0));
		flushSync();
		expect(box.value).toBe("");
		expect(localStorage.getItem("atlas.chat.draft.k")).toBeNull();
	});

	test("every change of the draft is told to the place", () => {
		const drafts = [];
		const { box } = composer({ ondraft: (d) => drafts.push(d.text) });
		type(box, "hel");
		expect(drafts.at(-1)).toBe("hel");
	});

	test("the place is asked about a key first, and what it takes is not sent", () => {
		const sent = [];
		const heard = [];
		const { box } = composer({
			onsend: (t) => sent.push(t),
			oninput: (t) => heard.push(t),
			onkey: (e) => e.key === "Enter",
		});
		type(box, "x");
		key(box, "Enter");
		expect(sent).toEqual([]);
		expect(heard).toEqual(["x"]);
	});

	test("read, write and prepend", () => {
		const { view, box } = composer({});
		view.write("world", 2);
		flushSync();
		view.prepend("hello", [{ id: "1", name: "a.png", url: "data:image/png;base64,AA" }]);
		flushSync();
		expect(view.read().value).toBe("hello\nworld");
		expect(box.value).toBe("hello\nworld");
		expect(document.querySelector(".thumb img").getAttribute("alt")).toBe("a.png");
	});
});

test("the picker's shortcut opens it, as the app reads a key", () => {
	// Inside a conversation: the shortcut is its own.
	const chat = document.body.appendChild(document.createElement("div"));
	chat.dataset.chat = "";
	const view = mount(ModelPicker, {
		target: chat,
		props: { engines: [], selection: { engine: "a", model: "b" }, onselect: () => {} },
	});
	done = () => unmount(view);
	flushSync();
	// The key as this platform sends it: ⇧⌘M on a Mac, Ctrl+Shift+M elsewhere.
	const press = { key: "M", code: "KeyM", shiftKey: true, [IS_MAC ? "metaKey" : "ctrlKey"]: true };
	chat.dispatchEvent(new KeyboardEvent("keydown", { ...press, bubbles: true, cancelable: true }));
	flushSync();
	expect(document.querySelector("input[type=search]")).not.toBeNull();
});
