// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fixture from "../../../../../../testdata/crew/crewmate_task_attachments.json" with { type: "json" };
import { until } from "../../../../test/until.ts";
import { mockModule } from "../../../../test/mockModule.ts";

// The Retry of a failed task in the thread (the failure card's button), against the real `TaskMessage`, `ChatState` and store: it sends the task
// again with the images the person sent (the Rust-written fixture's two), never the agent's captures, and it never
// touches what is being typed. Only the Tauri boundary is scripted; it records every host call.
// Reduced motion: the thread's pop-in transitions are instant, so unmounting a row never aborts a running animation.
const motion = await import("#lib/crew/motion.ts");
const instant = (transition) => (node, params) => ({ ...transition(node, params), delay: 0, duration: 0 });
await mockModule("#lib/crew/motion.ts", () => ({
	...motion,
	reducedMotion: true,
	msgIn: instant(motion.msgIn),
	msgOut: instant(motion.msgOut),
	embedIn: instant(motion.embedIn),
	collapseOut: instant(motion.collapseOut),
	rowIn: instant(motion.rowIn),
	optionIn: instant(motion.optionIn),
}));

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let imageFails = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd === "crewmate_attachment") {
			if (imageFails) throw new Error("gone");
			return fixture.attachment;
		}
		return a.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
// The failure card's Retry is a kit Button: the real one, so the test clicks what a person clicks.
await uiKit.useRealKit("Button");

// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
const { flushSync, mount, unmount } = await import("svelte");
const { default: CrewChatView } = await import("../../../../test/CrewChatHarness.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { clearAttachmentCache } = await import("#lib/crew/attachmentCache.ts");

const failed = {
	...fixture.task,
	id: "t-failed",
	state: "failed",
	ts: 1_700_000_000_000,
	prompt: "the header is cut off on this screen",
	attachments: [
		...fixture.task.attachments,
		{ ...fixture.task.attachments[0], name: "capture.png", source: "agent" },
	],
};

let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	imageFails = false;
	clearAttachmentCache();
	crew.selected = { hostKey: "", crewmateId: "crewmate-1" };
});
afterEach(() => {
	done?.();
	done = undefined;
});

function show() {
	const target = document.createElement("div");
	document.body.append(target);
	const chat = new ChatState();
	const crewmate = { id: "crewmate-1", name: "Pat", role: "r", agent: "claude", state: "idle", queued: 0 };
	const app = flushSync(() =>
		mount(CrewChatView, {
			target,
			props: { task: failed, crewmate, hostKey: "", chat, groupStart: true, now: 0, onterminal() {} },
		}),
	);
	done = () => (unmount(app), target.remove());
	const retry = [...target.querySelectorAll(".outcome button")].find((b) => b.textContent.trim() === "Retry");
	if (!retry) throw new Error("no Retry on the failed task's card");
	return { chat, click: () => retry.dispatchEvent(new MouseEvent("click", { bubbles: true })) };
}

const sent = () => calls.filter((c) => c.cmd === "crewmate_task");

describe("Retry on a failed task", () => {
	test("goes out with the images the person sent, not the ones the agent captured", async () => {
		const { click } = show();
		click();
		await until(() => sent().length === 1, "the retry reaching hostd");
		const task = sent()[0].args;
		expect(task.prompt).toBe("the header is cut off on this screen");
		expect(task.attachments.map((a) => a.name)).toEqual(["IMG_0412.png", "marked.jpg"]);
		expect(task.attachments.every((a) => a.data_b64)).toBe(true);
	});

	test("leaves the draft and its images alone", async () => {
		const { chat, click } = show();
		chat.prompt = "something I am typing";
		chat.images = [{ name: "mine.png", mime: "image/png", bytes: new Uint8Array([1]) }];
		click();
		await until(() => sent().length === 1, "the retry reaching hostd");
		expect(chat.prompt).toBe("something I am typing");
		expect(chat.images.map((i) => i.name)).toEqual(["mine.png"]);
	});

	test("an image that cannot be read again is said, and nothing goes out without it", async () => {
		imageFails = true;
		const { chat, click } = show();
		click();
		await until(() => calls.some((c) => c.cmd === "crewmate_attachment"), "the image being read");
		await new Promise((r) => setTimeout(r, 20));
		expect(sent()).toHaveLength(0);
		expect(chat.pending).toEqual([]);
	});
});
