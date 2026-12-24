// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// "Send privately": what leaves is what the person saw, minus what they removed, plus their sentence.
let available = true;
let sent: any = null;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: any) => {
		if (cmd === "report_available") return available;
		// Rust's preview: the same draft with the build facts, here with the home directory redacted.
		if (cmd === "report_preview")
			return {
				...args.draft,
				fingerprint: "0123456789abcdef",
				version: "1.5.0",
				os: "macos",
				arch: "aarch64",
				channel: "alpha",
				parts: args.draft.parts.map((p: any) => ({ ...p, text: p.text.replace("/Users/ana", "~") })),
			};
		if (cmd === "report_send") {
			sent = args.draft;
			return { status: "sent", number: 42 };
		}
		return null;
	},
}));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Checkbox", "Dialog", "TextArea");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: PrivateReport } = await import("./PrivateReport.svelte");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	document.body.innerHTML = "";
	available = true;
	sent = null;
});

const settle = async () => {
	for (let i = 0; i < 5; i++) {
		await tick();
		await Promise.resolve();
	}
	flushSync();
};
const button = (text: string) =>
	[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === text);

async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const report = {
		message: "boom in /Users/ana/x",
		stack: "at Editor.svelte:1:2",
		where: "Editor",
		context: { breadcrumbs: [{ at: 0, text: "opened secret-project" }] },
	};
	const app = mount(PrivateReport, { target, props: { report } });
	done = () => unmount(app);
	await settle();
}

test("a removed part is not sent, the sentence is, the shown text is the sent text and the number comes back", async () => {
	await render();
	button("Send privately").click();
	await settle();
	expect([...document.querySelectorAll("pre")].map((p) => p.textContent)).toContain("boom in ~/x");

	// One box per part, in the order shown: error, environment, stack, activity.
	document.querySelectorAll<HTMLElement>('[role="checkbox"], input[type="checkbox"]')[3].click();
	const note = document.querySelector("textarea");
	note.value = "I clicked Start";
	note.dispatchEvent(new Event("input", { bubbles: true }));
	await settle();
	button("Send").click();
	await settle();

	expect(sent.note).toBe("I clicked Start");
	expect(sent.parts.map((p) => p.id)).toEqual(["error", "environment", "stack"]);
	expect(sent.parts[0].text).toBe("boom in ~/x");
	expect(JSON.stringify(sent)).not.toContain("secret-project");
	expect(document.body.textContent).toContain("42");
});

test("a build that cannot send offers nothing", async () => {
	available = false;
	await render();
	expect(document.querySelector("button")).toBeNull();
});
