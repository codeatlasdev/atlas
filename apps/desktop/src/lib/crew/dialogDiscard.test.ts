// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// Flow audit, row 8: group instructions, an automation prompt or a new look were gone on Escape or a click outside.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd, a) => (a?.cmd === "group_instructions" ? { text: "saved" } : {}),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"Dialog",
	"Select",
	"TextField",
	"Tooltip",
	"Button/IconButton",
	"Tabs/Tabs",
	"Tabs/TabsList",
	"Tabs/TabsTrigger",
	"Tabs/TabsContent",
	"TextArea",
);
const animate = Element.prototype.animate;
afterAll(() => void (Element.prototype.animate = animate));
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});

const { flushSync, mount, unmount } = await import("svelte");
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { default: GroupConfigDialog } = await import("./workspace/GroupConfigDialog.svelte");
const { default: AutomationDialog } = await import("./automation/AutomationDialog.svelte");
const { default: CrewmateEditor } = await import("./CrewmateEditor.svelte");
const { defaultLook } = await import("#lib/crew/look.ts");

let done;
afterEach(() => {
	ask.current = null;
	done?.();
	done = undefined;
});

function open(Component, props) {
	const state = { open: true };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(Component, {
			target,
			props: {
				...props,
				get open() {
					return state.open;
				},
				set open(v) {
					state.open = v;
				},
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return state;
}
const escape = () => {
	document
		.querySelector("dialog")
		.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
	flushSync();
};
function type(el, value) {
	el.value = value;
	el.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
}
async function keptUnlessDiscarded(state) {
	escape();
	expect(state.open, "nothing typed is lost without a yes").toBe(true);
	expect(ask.current).not.toBeNull();
	ask.current.resolve(true);
	await until(() => !state.open, "discarded");
}

const group = { id: "g", name: "g", projects: [], defaults: {}, teams: [] };
const textarea = () => document.querySelector("dialog textarea");

test("group instructions: clean closes at once, typed ones ask", async () => {
	const clean = open(GroupConfigDialog, { hostKey: "", group });
	await until(() => (flushSync(), textarea()?.value === "saved"), "the saved text");
	escape();
	expect([clean.open, ask.current]).toEqual([false, null]);
	done();

	const state = open(GroupConfigDialog, { hostKey: "", group });
	await until(() => (flushSync(), textarea()?.value === "saved"), "the saved text");
	type(textarea(), "saved, and more");
	await keptUnlessDiscarded(state);
});

test("an automation prompt: clean closes at once, a typed one asks", async () => {
	const clean = open(AutomationDialog, { crewmateName: "Ada" });
	await until(() => (flushSync(), textarea()), "the form");
	escape();
	expect([clean.open, ask.current]).toEqual([false, null]);
	done();

	const state = open(AutomationDialog, { crewmateName: "Ada" });
	await until(() => (flushSync(), textarea()), "the form");
	type(document.querySelector("#auto-prompt"), "review the pull requests");
	await keptUnlessDiscarded(state);
});

test("a new look: clean closes at once, a changed one asks", async () => {
	const clean = open(CrewmateEditor, { look: defaultLook("x"), seed: "x" });
	const randomize = () =>
		[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "Randomize");
	await until(() => (flushSync(), randomize()), "the editor");
	escape();
	expect([clean.open, ask.current]).toEqual([false, null]);
	done();

	const state = open(CrewmateEditor, { look: defaultLook("x"), seed: "x" });
	await until(() => (flushSync(), randomize()), "the editor");
	randomize().click();
	flushSync();
	await keptUnlessDiscarded(state);
});

test("group settings left while open keep what was typed; discarding forgets it", async () => {
	const group = {
		id: "draft",
		name: "shop",
		projects: [],
		members: [],
		status: "active",
		defaults: {},
		teams: [],
	};
	const box = () => document.querySelector("textarea");
	const again = async () => {
		const state = open(GroupConfigDialog, { hostKey: "ssh:u@box", group });
		await until(() => box()?.value !== "", "the instructions");
		return state;
	};
	await again();
	type(box(), "half typed");
	done();
	const state = await again();
	await until(() => box().value === "half typed", "the draft");
	escape();
	await until(() => ask.current, "the question");
	ask.current.resolve(true);
	await until(() => !state.open, "closed");
	done();
	await again();
	expect(box().value).toBe("saved");
});
