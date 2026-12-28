// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import fixture from "../../../../../../testdata/crew/crew_voice.json" with { type: "json" };
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// The crew chat itself (`CrewChat` on the shared chat) as a person meets it: the microphone in its box (hold to talk,
// the live words, why it failed, the dictated mark), what the box offers, a task opened from the Board and the pictures
// the agent captured. Only the shell's microphone and the crew server are fakes.
const PNG = "iVBORw0KGgo=";
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let voice: Record<string, unknown> = fixture.status_on;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd === "crew_voice_status") return voice;
		if (a.cmd === "crewmate_voice_put") return { upload: "u1", bytes: 0 };
		if (a.cmd === "crewmate_transcribe")
			return { text: "open src slash main", engine: { label: "whisper.cpp (small)" } };
		if (a.cmd === "crewmate_attachment")
			return { name: a.args.name, mime: "image/png", data_b64: PNG, bytes_len: 8, offset: 0, last: true };
		return a.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const mic = { live: false, cancelled: 0 };
await mockModule("#lib/crew/voice/native.ts", () => ({
	nativeMic: {
		start: async () => void (mic.live = true),
		async stop() {
			if (!mic.live) return null;
			mic.live = false;
			return { reason: "requested", bytes: 100, seconds: 1 };
		},
		cancel: async () => void (mic.cancelled++, (mic.live = false)),
		read: async (offset: number, max: number) => ({
			data: new Uint8Array(100).fill(1).slice(offset, offset + max),
			total: 100,
			live: mic.live,
		}),
		openSettings: async () => {},
		onLevel: async () => () => {},
		onStopped: async () => () => {},
	},
}));
await (await import("../../../../test/uiKit.ts")).installUiKit();
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Harness } = await import("../../../../test/CrewChatHarness.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { voiceStatus } = await import("#lib/crew/voice/status.svelte.ts");
const { IS_MAC } = await import("#lib/keys.ts");

const settle = async () => {
	for (let i = 0; i < 30; i++) await Promise.resolve();
	flushSync();
	await tick();
};

const mate = { id: "c1", name: "Ada", role: "r", agent: "omp", state: "idle", queued: 0 };
const task = (id: string, extra = {}) => ({
	id,
	ts: 1_700_000_000_000,
	source: "desktop",
	prompt: `ask ${id}`,
	state: "done",
	result: "ok",
	...extra,
});

let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	voice = fixture.status_on;
	mic.live = false;
	mic.cancelled = 0;
	localStorage.clear();
	crew.runs.clear();
	crew.focusTask = null;
	crew.tasks = [];
	crew.selected = { hostKey: "", crewmateId: "c1" };
});
afterEach(() => {
	done?.();
	done = undefined;
	// A failed read of a crew server schedules its own retry on the shared store: it must not outlive the test.
	crew.dispose();
});

async function open(tasks = [task("t1")], chat = new ChatState()) {
	await voiceStatus.load("");
	crew.tasks = [...tasks].reverse();
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(Harness, { target, props: { tasks, crewmate: mate, hostKey: "", chat } }),
	);
	done = () => (unmount(app), target.remove());
	await settle();
	return { target, chat, box: target.querySelector("textarea") as HTMLTextAreaElement };
}

const button = (t: Element) =>
	[...t.querySelectorAll("button")].find((b) => /Dictate|dictat/i.test(b.getAttribute("aria-label") ?? ""));
const chord = (el: EventTarget, type = "keydown") =>
	el.dispatchEvent(
		new KeyboardEvent(type, {
			code: "KeyM",
			key: "M",
			shiftKey: true,
			metaKey: IS_MAC,
			ctrlKey: !IS_MAC,
			bubbles: true,
			cancelable: true,
		}),
	);
const press = (el: Element, key: string) =>
	el.dispatchEvent(new KeyboardEvent("keydown", { key, code: key, bubbles: true, cancelable: true }));
const type = (el: HTMLTextAreaElement, value: string) => {
	el.value = value;
	el.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};

describe("the microphone of the crew's box", () => {
	test("while it listens it says so; a held chord let go puts the words in the box, unsent and marked dictated", async () => {
		const { target, box, chat } = await open();
		type(box, "fix the");
		box.setSelectionRange(7, 7);
		const now = Date.now();
		const clock = spyOn(Date, "now").mockReturnValue(now);
		try {
			chord(box);
			await settle();
			expect(target.querySelector("[data-mic-live]")?.textContent).toContain("Microphone is on");
			expect(button(target).getAttribute("aria-label")).toBe("Stop dictating");
			// Held longer than a tap: the release means stop.
			clock.mockReturnValue(now + 600);
			chord(window, "keyup");
			await until(() => box.value !== "fix the", "the words in the box");
		} finally {
			clock.mockRestore();
		}
		expect(box.value).toBe("fix the open src slash main");
		expect(chat.dictation.dictated).toBe(true);
		expect(calls.some((c) => c.cmd === "crewmate_task")).toBe(false);
		press(box, "Enter");
		await until(() => calls.some((c) => c.cmd === "crewmate_task"), "the message going out");
		expect(calls.find((c) => c.cmd === "crewmate_task").args).toMatchObject({ dictated: true });
	});

	test("Escape while listening cancels, keeps the draft and gives the microphone back", async () => {
		const { target, box } = await open();
		type(box, "keep");
		chord(box);
		await settle();
		press(box, "Escape");
		await settle();
		expect(mic.cancelled).toBe(1);
		expect(box.value).toBe("keep");
		expect(target.querySelector("[data-mic-live]")).toBeNull();
	});

	test("leaving the chat while it listens gives the microphone back", async () => {
		const { box } = await open();
		chord(box);
		await settle();
		done();
		done = undefined;
		await settle();
		expect(mic.live).toBe(false);
	});

	test("a crew with dictation off says so and never opens the microphone", async () => {
		voice = { ...fixture.status_on, enabled: false };
		const { target, box } = await open();
		chord(box);
		await settle();
		await until(() => target.querySelector("[role=alert]"), "the refusal said");
		expect(mic.live).toBe(false);
	});
});

describe("what the crew's box offers", () => {
	test("no commands or files to complete: nothing promises them and typing / or @ opens no list", async () => {
		const { target, box } = await open();
		expect(box.placeholder).toBe("Message");
		for (const typed of ["/", "@"]) {
			type(box, typed);
			expect(target.querySelector("[role=listbox]")).toBeNull();
		}
	});

	test("a follow-up is named above the box until it is dropped", async () => {
		const { target, chat } = await open();
		chat.startFollowUp(task("t1"));
		await settle();
		expect(target.querySelector("[data-following]").textContent).toContain("ask t1");
		target.querySelector("[data-following] button").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(chat.followUp).toBeNull();
		expect(target.querySelector("[data-following]")).toBeNull();
	});

	test("a file that is not an image is refused and the box takes nothing", async () => {
		const chat = new ChatState();
		const held = await chat.accept([new File(["<svg/>"], "a.svg", { type: "image/svg+xml" })], []);
		expect(held).toEqual([]);
		const png = new File([Uint8Array.from(atob(PNG), (c) => c.charCodeAt(0))], "a.png", {
			type: "image/png",
		});
		expect((await chat.accept([png], [])).map((a) => a.name)).toEqual(["a.png"]);
	});

	// Review 1: the box adds what is returned to what it holds; returning both broke the chat on the second picture.
	test("a second picture, and a refused one, add only what is new", async () => {
		const chat = new ChatState();
		const png = (name) =>
			new File([Uint8Array.from(atob(PNG), (c) => c.charCodeAt(0))], name, { type: "image/png" });
		const first = await chat.accept([png("a.png")], []);
		expect((await chat.accept([png("b.png")], first)).map((a) => a.name)).toEqual(["b.png"]);
		expect(await chat.accept([new File(["x"], "c.txt", { type: "text/plain" })], first)).toEqual([]);
	});
});

describe("a task opened from the Board", () => {
	test("is brought into view in the thread, and the request is spent", async () => {
		const tasks = Array.from({ length: 30 }, (_, i) => task(`t${i}`));
		crew.focusTask = "t2";
		const { target } = await open(tasks);
		await until(() => crew.focusTask === null, "the task taken");
		await until(() => target.textContent.includes("ask t2"), "the task's turn drawn");
	});
});

describe("the pictures the agent captured", () => {
	test("leaving the chat lets the pictures' memory go (review 11)", async () => {
		const shot = { name: "gone.png", mime: "image/png", bytes_len: 8, sha256: "def456", source: "agent" };
		const made = spyOn(URL, "createObjectURL").mockReturnValue("blob:gone");
		const freed = spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
		const observer = globalThis.IntersectionObserver;
		globalThis.IntersectionObserver = undefined;
		try {
			const { target } = await open([task("t1", { attachments: [shot] })]);
			await until(() => target.querySelector('img[src="blob:gone"]'), "the capture shown");
			done();
			done = undefined;
			await settle();
			expect(freed).toHaveBeenCalledWith("blob:gone");
		} finally {
			made.mockRestore();
			freed.mockRestore();
			globalThis.IntersectionObserver = observer;
		}
	});

	test("are read from the crew server by task and name and shown in the thread", async () => {
		const shot = { name: "shot.png", mime: "image/png", bytes_len: 8, sha256: "abc123", source: "agent" };
		const urls = spyOn(URL, "createObjectURL").mockReturnValue("blob:shot");
		// happy-dom lays nothing out: without an observer every picture counts as near the view.
		const observer = globalThis.IntersectionObserver;
		globalThis.IntersectionObserver = undefined;
		try {
			const { target } = await open([task("t1", { attachments: [shot] })]);
			await until(() => target.querySelector('img[src="blob:shot"]'), "the capture shown");
		} finally {
			urls.mockRestore();
			globalThis.IntersectionObserver = observer;
		}
		expect(calls.find((c) => c.cmd === "crewmate_attachment").args).toMatchObject({
			id: "c1",
			task: "t1",
			name: "shot.png",
		});
	});
});
