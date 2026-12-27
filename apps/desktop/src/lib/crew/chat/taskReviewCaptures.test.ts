// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";
import attachments from "../../../../../../testdata/crew/crewmate_task_attachments.json" with { type: "json" };

// Dogfood round 3 (B-G1): a crewmate's captures showed in the review card only as a count ("8 captures") and a click did
// nothing, so nobody could see the screenshots. The real `TaskReview` over the real Rust `Task` of a finished run
// (`crewmate_task_review.json`, two captures), the real `hostCall` and the real piece-by-piece fetch; only the Tauri
// boundary is stubbed, answering `crewmate_attachment` with the bytes message the Rust serializer wrote.
const task = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/crewmate_task_review.json"), "utf8"),
);
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let failing: string | null = null;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (failing && a.args.name === failing) throw new Error("gone");
		return { ...attachments.attachment, name: a.args.name };
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: TaskReview } = await import("./TaskReview.svelte");
const { clearAttachmentCache } = await import("../attachmentCache.ts");
const { captureParts } = await import("./taskReview.ts");

const { createObjectURL, revokeObjectURL } = URL;
const realObserver = globalThis.IntersectionObserver;
afterAll(() => {
	Object.assign(URL, { createObjectURL, revokeObjectURL });
	globalThis.IntersectionObserver = realObserver;
});
const revoked: string[] = [];
let n = 0;
URL.createObjectURL = () => `blob:test/${n++}`;
URL.revokeObjectURL = (u: string) => void revoked.push(u);

// A thumbnail is fetched when it scrolls into view: this observer says which of them is visible.
const observed = new Set<Element>();
const callbacks = new Map<Element, (e: unknown[]) => void>();
globalThis.IntersectionObserver = class {
	constructor(cb) {
		this.cb = cb;
	}
	observe(el) {
		observed.add(el);
		callbacks.set(el, this.cb);
	}
	disconnect() {}
	unobserve() {}
};
const scrollIntoView = (el: Element) => callbacks.get(el)?.([{ isIntersecting: true, target: el }]);

let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	revoked.length = 0;
	observed.clear();
	callbacks.clear();
	failing = null;
	clearAttachmentCache();
});
afterEach(() => {
	done?.();
	done = undefined;
});

const settle = async () => {
	let last = "";
	for (let i = 0; i < 50; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
		const now = document.body.innerHTML;
		if (now === last) return;
		last = now;
	}
};

function show(review = task.review) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(TaskReview, {
			target,
			props: { review, taskId: task.id, crewmateId: "crewmate-review", hostKey: "ssh:crew@box" },
		}),
	);
	done = () => (unmount(app), target.remove());
	return target;
}
const thumbs = (t: Element) => [...t.querySelectorAll("li.capture")];
const key = (code: string) =>
	window.dispatchEvent(new KeyboardEvent("keydown", { key: code, bubbles: true }));
const viewer = () => document.querySelector("[role=dialog]");

describe("the captures of a finished task, in its review card", () => {
	test("each capture is a thumbnail named by browser, width and theme, and nothing is fetched until it scrolls into view", async () => {
		const target = show();
		await settle();
		expect(thumbs(target)).toHaveLength(2);
		expect(calls).toHaveLength(0);
		const buttons = [...target.querySelectorAll("li.capture [aria-label]")].map((e) =>
			e.getAttribute("aria-label"),
		);
		expect(buttons).toEqual([
			"Loading Chromium, 390 px, dark theme",
			"Loading Chromium, 1440 px, dark theme",
		]);

		scrollIntoView(thumbs(target)[1]);
		await settle();
		// Only the one in view was asked for, by the name hostd recorded, on the right crewmate, task and server.
		expect(calls.map((c) => c.cmd)).toEqual(["crewmate_attachment"]);
		expect(calls[0].args).toMatchObject({
			id: "crewmate-review",
			task: task.id,
			name: "chromium-1440-dark.png",
			host: "ssh:crew@box",
		});
		const img = target.querySelector("img");
		expect(img.alt).toBe("Chromium, 1440 px, dark theme");
		expect(img.src).toContain("blob:test/");
	});

	test("a click opens the capture full size; arrows move between captures, Escape closes", async () => {
		const target = show();
		await settle();
		for (const li of thumbs(target)) scrollIntoView(li);
		await settle();
		const open = target.querySelector("li.capture button");
		expect(open.getAttribute("aria-label")).toBe("Open Chromium, 390 px, dark theme");
		open.click();
		await settle();

		expect(viewer()).not.toBeNull();
		expect(viewer().getAttribute("aria-modal")).toBe("true");
		expect(viewer().querySelector("img").alt).toBe("Chromium, 390 px, dark theme");
		expect(viewer().textContent).toContain("1 of 2");

		key("ArrowRight");
		await settle();
		expect(viewer().querySelector("img").alt).toBe("Chromium, 1440 px, dark theme");
		expect(viewer().textContent).toContain("2 of 2");
		// The last one has nothing after it.
		key("ArrowRight");
		await settle();
		expect(viewer().textContent).toContain("2 of 2");
		key("ArrowLeft");
		await settle();
		expect(viewer().textContent).toContain("1 of 2");

		key("Escape");
		await settle();
		expect(viewer()).toBeNull();
	});

	test("the viewer has labelled previous, next and close buttons, and focus goes into it and comes back", async () => {
		const target = show();
		await settle();
		for (const li of thumbs(target)) scrollIntoView(li);
		await settle();
		const open = target.querySelector("li.capture button");
		open.focus();
		open.click();
		await settle();
		const labels = [...viewer().querySelectorAll("button[aria-label]")].map((b) =>
			b.getAttribute("aria-label"),
		);
		expect(labels).toEqual(expect.arrayContaining(["Previous capture", "Next capture", "Close"]));
		expect(viewer().contains(document.activeElement)).toBe(true);
		viewer().querySelector("[aria-label=Close]").click();
		await settle();
		expect(viewer()).toBeNull();
		expect(document.activeElement).toBe(open);
	});

	test("opening a capture whose thumbnail has not loaded fetches it once, the thumbnail's fetch is reused", async () => {
		const target = show();
		await settle();
		scrollIntoView(thumbs(target)[0]);
		await settle();
		target.querySelector("li.capture button").click();
		await settle();
		expect(calls.filter((c) => c.args.name === "chromium-390-dark.png")).toHaveLength(1);
		// The next one is not in view yet: the viewer fetches it when it is shown.
		key("ArrowRight");
		await settle();
		expect(calls.filter((c) => c.args.name === "chromium-1440-dark.png")).toHaveLength(1);
		expect(viewer().querySelector("img").alt).toBe("Chromium, 1440 px, dark theme");
	});

	test("a capture that cannot be fetched says so on that one, the others still show", async () => {
		failing = "chromium-390-dark.png";
		const target = show();
		await settle();
		for (const li of thumbs(target)) scrollIntoView(li);
		await settle();
		const first = thumbs(target)[0];
		expect(first.querySelector("img")).toBeNull();
		expect(first.querySelector("[aria-label]").getAttribute("aria-label")).toBe(
			"Chromium, 390 px, dark theme could not be loaded",
		);
		expect(thumbs(target)[1].querySelector("img")).not.toBeNull();
	});

	test("a task with no captures shows no gallery", async () => {
		const target = show({ ...task.review, captures: [] });
		await settle();
		expect(thumbs(target)).toHaveLength(0);
	});
});

describe("how a capture is named", () => {
	test("the runner's file names read as browser, width and theme, with or without the dedupe suffix", () => {
		expect(captureParts("chromium-390-light.png")).toEqual({
			engine: "chromium",
			width: 390,
			theme: "light",
		});
		expect(captureParts("webkit-1440px-dark.png")).toEqual({ engine: "webkit", width: 1440, theme: "dark" });
		expect(captureParts("webkit-1440-dark-2.png")).toEqual({ engine: "webkit", width: 1440, theme: "dark" });
	});
	test("any other name is shown as it is", () => {
		expect(captureParts("home-page.png")).toBeNull();
	});
});
