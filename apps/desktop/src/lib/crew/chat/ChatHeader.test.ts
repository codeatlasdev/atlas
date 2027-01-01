// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, mock, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The chat header against the real component and the real kit menu: the pill opens the profile (not a settings dialog),
// its "…" is the crewmate's one menu, and from the moment a message is sent it says "Starting…" until the task exists,
// and "Still starting…" when no sign of the run came for 10 seconds, never silent.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuSub",
	"DropdownMenu/DropdownMenuSubTrigger",
	"DropdownMenu/DropdownMenuRadioGroup",
	"DropdownMenu/DropdownMenuRadioItem",
	"ContextMenu",
);
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Header } = await import("./ChatHeader.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");

const crewmate = {
	id: "c1",
	name: "Nami",
	role: "",
	agent: "omp",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
};
let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	crewNav.closePanel();
	mock.restore();
});

function setup(props = {}, server = {}) {
	const mate = props.crewmate ?? crewmate;
	crew.servers = [{ key: "h1", name: "box", ok: true, statusCap: true, crewmates: [mate], ...server }];
	crew.selected = { hostKey: "h1", crewmateId: mate.id, hostName: "box" };
	crew.runs.clear();
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(Header, {
			target,
			props: {
				crewmate: mate,
				agentLabel: "omp",
				now: Date.now(),
				hostOnline: true,
				serverName: "box",
				onterminal() {},
				onstop() {},
				...props,
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return { target };
}
const settle = async () => (flushSync(), await tick(), await new Promise((r) => setTimeout(r, 30)));
const status = (t: Element) => t.querySelector(".pill-status").textContent.replace(/\s+/g, " ").trim();

describe("the pill and the menu", () => {
	test("the pill opens the profile of the crewmate; there is no chevron promising a menu", () => {
		const { target } = setup();
		const pill = target.querySelector(".header-pill");
		expect(pill.getAttribute("aria-label")).toBe("Open the profile of Nami");
		pill.click();
		expect(crewNav.panel).toEqual({ kind: "profile", hostKey: "h1", crewmateId: "c1", focus: undefined });
		expect(target.querySelector(".pill-chevron")).toBeNull();
	});

	test("the … is the crewmate's menu, with the same items as the row", async () => {
		const { target } = setup();
		target.querySelector(".crewmate-more").click();
		await settle();
		const items = [...document.querySelectorAll("[role=menuitem]")].map((e) => e.textContent.trim());
		expect(items).toContain("Message");
		expect(items).toContain("View profile");
		expect(items).toContain("Rename");
		expect(items).toContain("Customize look");
		expect(items).toContain("Delete");
	});

	test("an idle crewmate shows its engine, a paused one the shared Paused chip", () => {
		expect(status(setup().target)).toContain("omp");
		done();
		const paused = setup({ crewmate: { ...crewmate, status: "paused" }, status: "paused" });
		expect(paused.target.querySelector(".presence-chip").textContent.trim()).toBe("Paused");
	});
});

describe("sending (competitor #1)", () => {
	test("from the send until the task exists it says Starting…, then it says what the work is", async () => {
		const { target } = setup({ sending: true });
		await settle();
		expect(status(target)).toContain("Starting…");
		expect(target.querySelector(".presence-chip").dataset.presence).toBe("starting");
		done();
		const working = setup({
			crewmate: { ...crewmate, state: "working", running_task: { id: "t1" } },
			runningStart: Date.now() - 65_000,
		});
		expect(status(working.target)).toContain("Working · 1m");
	});

	test("after 10 seconds with no sign of it, it says Still starting…", async () => {
		const { target } = setup({ sending: true, now: Date.now() + 11_000 });
		await settle();
		expect(status(target)).toContain("Still starting…");
		expect(status(target)).not.toContain("Starting… ");
	});

	test("a started task with no run event for 10 seconds, on a server that sends them, is still starting", () => {
		const working = { ...crewmate, state: "working", running_task: { id: "t1" } };
		const silent = setup(
			{ crewmate: working, runningStart: Date.now() - 12_000, now: Date.now() },
			{ runCap: true },
		);
		expect(status(silent.target)).toContain("Still starting…");
		done();
		// The run spoke: it is working.
		crew.runs.clear();
		const spoke = setup(
			{ crewmate: working, runningStart: Date.now() - 12_000, now: Date.now() },
			{ runCap: true },
		);
		crew.runs.set("t1", { id: "t1", seq: 1, gen: 0, held: [], items: [] });
		flushSync();
		expect(status(spoke.target)).toContain("Working");
		expect(status(spoke.target)).not.toContain("Still starting");
		done();
		// A server without run events never speaks: it is not called silent.
		const old = setup({ crewmate: working, runningStart: Date.now() - 12_000, now: Date.now() });
		expect(status(old.target)).not.toContain("Still starting");
	});
});

describe("Terminal and Stop", () => {
	const running = (extra = {}) => ({
		...crewmate,
		state: "working",
		running_task: { id: "t1", pane: "crew:c1:t1" },
		...extra,
	});
	const buttons = (t: Element) =>
		[...t.querySelectorAll(".head-btn")].map((b) => b.getAttribute("aria-label"));

	test("Terminal shows only for a task that runs in a terminal; a headless engine has none", () => {
		expect(buttons(setup({ crewmate: running() }).target)).toEqual(["Terminal", "Stop"]);
		done();
		expect(buttons(setup({ crewmate: running({ engine: { kind: "claude" } }) }).target)).toEqual(["Stop"]);
	});

	test("once Stop is asked it says Stopping… and cannot be pressed again", () => {
		let stops = 0;
		const { target } = setup({ crewmate: running(), stopping: true, onstop: () => stops++ });
		const stop = target.querySelector(".head-btn.danger");
		expect(stop.getAttribute("aria-label")).toBe("Stopping…");
		expect(stop.disabled).toBe(true);
		stop.click();
		expect(stops).toBe(0);
	});
});
