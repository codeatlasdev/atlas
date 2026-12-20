// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";

// "New task" (⌘K, #1259) over the real reply of hostd (testdata/crew/first_mate.json, written by its tests) and the real kit
// Dialog, Select and TextArea: the recipient is the first mate and says so, it can be changed, and the words go to the one chosen.
const real = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../testdata/crew/first_mate.json"), "utf8"),
);
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let marked = true;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list") return [{ host: "new", name: "New" }];
		if (cmd !== "host_call") return undefined;
		calls.push({ cmd: a.cmd, args: a.args });
		switch (a.cmd) {
			case "info":
				return { version: "1.5.0", caps: ["pty_attach_raw", "crewmate_status", "first_mate"] };
			case "crewmate_list":
				// Only the crew server has a crew; this computer's own list is empty.
				if (a.args.host !== "ssh:new") return { crewmates: [], paused: false };
				return {
					crewmates: real.crewmate_list.map((c) => {
						const { first_mate, ...rest } = c;
						return {
							role: "",
							agent: "omp",
							approval: "ask",
							mode: "ask",
							state: "idle",
							queued: 0,
							status: "active",
							...rest,
							...(marked && first_mate ? { first_mate } : {}),
						};
					}),
					paused: false,
				};
			case "crewmate_task":
				return { task: { id: "t1", state: "queued", prompt: a.args.prompt } };
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Dialog", "Select", "TextArea", "Button");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { firstMate } = await import("./workspace/firstMate.svelte.ts");
const { default: NewTaskDialog } = await import("./NewTaskDialog.svelte");
const { until } = await import("../../../test/until.ts");

let done: (() => void) | undefined;
beforeAll(async () => {
	await crew.init();
	await until(() => crew.servers.every((h) => h.firstMateCap !== undefined), "the capabilities are read");
});
beforeEach(async () => {
	localStorage.clear();
	firstMate.reload();
	calls.length = 0;
	marked = true;
	await crew.refreshHost("ssh:new");
});
afterEach(async () => {
	done?.();
	done = undefined;
	for (let i = 0; i < 5; i++) await tick();
	document.body.innerHTML = "";
});

async function open() {
	const target = document.createElement("div");
	document.body.append(target);
	let closed = 0;
	const app = flushSync(() =>
		mount(NewTaskDialog, { target, props: { open: true, onclose: () => closed++ } }),
	);
	done = () => unmount(app);
	for (let i = 0; i < 5; i++) await tick();
	flushSync();
	return { closed: () => closed };
}
const select = () => document.querySelector(".ca-sel button");
const area = () => document.querySelector("textarea");
const sendButton = () =>
	[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "Send task");
async function type(text: string) {
	area().value = text;
	area().dispatchEvent(new Event("input", { bubbles: true }));
	for (let i = 0; i < 3; i++) await tick();
	flushSync();
}

describe("New task", () => {
	test("the recipient is the first mate and the dialog says so", async () => {
		await open();
		expect(document.body.textContent).toContain("New task");
		expect(select().textContent).toContain("Ana (first mate)");
	});

	test("Send is off until there are words, then the first mate has them", async () => {
		const d = await open();
		expect(sendButton().disabled).toBe(true);
		await type("look at the build");
		expect(sendButton().disabled).toBe(false);
		sendButton().click();
		await until(() => calls.some((c) => c.cmd === "crewmate_task"), "the task is sent");
		const task = calls.find((c) => c.cmd === "crewmate_task");
		expect(task.args.id).toBe("<ana>");
		expect(task.args.prompt).toBe("look at the build");
		await until(() => d.closed() === 1, "the dialog closes");
	});

	test("another crewmate can be chosen and then has the words", async () => {
		await open();
		select().click();
		await tick();
		flushSync();
		const options = [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim());
		// The kit renders each option twice (the list and its measuring copy): what matters is the labels and their order.
		expect([...new Set(options)]).toEqual(["Ana (first mate)", "Bruno", "Pat"]);
		[...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === "Bruno").click();
		for (let i = 0; i < 5; i++) await tick();
		flushSync();
		await type("and this one");
		sendButton().click();
		await until(() => calls.some((c) => c.cmd === "crewmate_task"), "the task is sent");
		expect(calls.find((c) => c.cmd === "crewmate_task").args.id).toBe("<bruno>");
	});

	test("with nobody marked the recipient is not guessed: Send stays off until one is chosen", async () => {
		marked = false;
		await crew.refreshHost("ssh:new");
		await until(
			() => !crew.servers.find((h) => h.key === "ssh:new").crewmates.some((c) => c.first_mate),
			"the list no longer marks anybody",
		);
		await open();
		await type("hello");
		expect(select().textContent).not.toContain("(first mate)");
		expect(sendButton().disabled).toBe(true);
	});
});
