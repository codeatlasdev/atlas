// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// Follow how it ends (#1315) in the crewmate's menu and the task's menu, on the real components and the real store. Only hostd
// is a fake: `member_prefs` says who the person is and what they follow, and `member_prefs_set` keeps what it is given. The item
// is its own chunk, loaded when the menu opens, so the tests also pin that it appears once it has loaded.
type Call = { cmd: string; args: Record<string, unknown> };
const calls: Call[] = [];
let prefs: { owner: boolean; follows: string[] };
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd?: string; args?: Record<string, unknown> } = {}) => {
		calls.push({ cmd: a?.cmd, args: a?.args });
		if (a?.cmd === "member_prefs") return { ...prefs, notify: {} };
		if (a?.cmd === "member_prefs_set") {
			prefs = { ...prefs, follows: a.args.follows };
			return { ...prefs, notify: {} };
		}
		return a?.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit(
	"Button",
	"DropdownMenu/DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuSub",
	"DropdownMenu/DropdownMenuSubTrigger",
	"DropdownMenu/DropdownMenuRadioGroup",
	"DropdownMenu/DropdownMenuRadioItem",
);
// Transitions run to their end at once, so unmounting a test never aborts one mid-way.
const instant = (transition) => (node, params) => ({ ...transition(node, params), delay: 0, duration: 0 });
const { mockModule } = await import("../../../test/mockModule.ts");
const motion = await import("#lib/crew/motion.ts");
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
const svelteTransition = await import("svelte/transition");
await mockModule("svelte/transition", () => ({ ...svelteTransition, fly: instant(svelteTransition.fly) }));

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewmateMore } = await import("./workspace/CrewmateMore.svelte");
const { default: CrewChatView } = await import("../../../test/CrewChatHarness.svelte");
const { ChatState } = await import("./chat/chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const mate = { id: "c1", name: "Pat", role: "r", agent: "claude", state: "idle", queued: 0 };
// The store keeps what it read of a server: each test is another server.
let host = "";
let n = 0;
let done: (() => void) | undefined;
beforeEach(() => {
	prefs = { owner: false, follows: ["crewmate:other"] };
	host = `ssh:srv${n++}`;
});
afterEach(() => {
	done?.();
	done = undefined;
	calls.length = 0;
	document.body.innerHTML = "";
});
const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
const items = () => [...document.querySelectorAll("[role=menuitem]")];
const item = (text: string) => items().find((e) => e.textContent.trim() === text);
const written = () => calls.filter((c) => c.cmd === "member_prefs_set").map((c) => c.args.follows);

function mountInto(component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	done = () => (unmount(app), target.remove());
	return target;
}
async function openCrewmateMenu() {
	crew.servers = [{ key: host, name: "box", ok: true, crewmates: [mate] }];
	const t = mountInto(CrewmateMore, { hostKey: host, crewmate: mate });
	t.querySelector("button.crewmate-more").click();
	await settle();
	return t;
}
async function openTaskMenu(task) {
	crew.selected = { hostKey: host, crewmateId: "c1" };
	const t = mountInto(CrewChatView, {
		task: { id: "t1", ts: 1, source: "desktop", prompt: "go", steps: [], ...task },
		crewmate: mate,
		hostKey: host,
		chat: new ChatState(),
		groupStart: true,
		now: 1,
		onterminal() {},
	});
	t.querySelector("button[aria-label='Task actions']").click();
	await settle();
	return t;
}

describe("the crewmate's menu", () => {
	test("a member's menu offers Follow, which follows and stops, keeping what they followed before", async () => {
		await openCrewmateMenu();
		await until(() => item("Follow how it ends"), "Follow is in the menu");
		item("Follow how it ends").click();
		await until(() => written().length === 1, "the follow is stored");
		expect(written()[0]).toEqual(["crewmate:other", "crewmate:c1"]);

		// The menu closes on a choice; it says Stop once it is followed.
		crew.servers = [{ key: host, name: "box", ok: true, crewmates: [mate] }];
		document.querySelector("button.crewmate-more").click();
		await settle();
		await until(() => item("Stop following how it ends"), "the item now says Stop");
		item("Stop following how it ends").click();
		await until(() => written().length === 2, "the follow is taken off");
		expect(written()[1]).toEqual(["crewmate:other"]);
	});

	test("the owner's menu has no Follow: they follow nothing", async () => {
		prefs = { owner: true, follows: [] };
		await openCrewmateMenu();
		await until(() => calls.some((c) => c.cmd === "member_prefs"), "prefs are read");
		await settle();
		expect(items().length).toBeGreaterThan(0);
		expect(item("Follow how it ends")).toBeUndefined();
		expect(calls.some((c) => c.cmd === "member_prefs_set")).toBe(false);
	});
});

describe("a task's menu", () => {
	test("a task that has not ended offers Follow; once followed it offers to stop", async () => {
		await openTaskMenu({ state: "running", pane: "crew:c1:t1" });
		await until(() => item("Follow how it ends"), "Follow is in the menu");
		item("Follow how it ends").click();
		await until(() => written().length === 1, "the follow is stored");
		expect(written()[0]).toEqual(["crewmate:other", "task:t1"]);

		document.querySelector("button[aria-label='Task actions']").click();
		await settle();
		await until(() => item("Stop following how it ends"), "the item now says Stop");
	});

	test("an ended task has nothing to follow: its menu has no Follow", async () => {
		await openTaskMenu({ state: "done", result: "ok" });
		await until(() => calls.some((c) => c.cmd === "member_prefs") || items().length > 0, "the menu is open");
		await settle();
		expect(items().map((e) => e.textContent.trim())).not.toContain("Follow how it ends");
	});
});
