// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The recruit panel against the real components: a project the crew server cannot open leaves the question on screen
 * with the box to answer again (it used to leave nothing), and the offer card's Recruit button is the only thing that
 * creates the crewmate.
 */
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

const HOST = "ssh:atlas-crew@box";
let calls: string[] = [];
let offline = false;

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name: string, a: Record<string, unknown> = {}) => {
		if (name === "crew_agent_check" && offline) throw "ssh: connect to host box port 22: Operation timed out";
		if (name === "crew_agent_check")
			return { installed: a.agentId === "omp", signed_in: a.agentId === "omp" };
		if (name !== "host_call") return null;
		calls.push(a.cmd);
		if (a.cmd === "fs_stat") throw new Error("No such file or directory");
		if (a.cmd === "crewmate_create") return { id: "new1" };
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button", "Dialog");
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});
Element.prototype.scrollTo ??= () => {};

const { flushSync, mount, unmount, tick } = await import("svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { default: Panel } = await import("./RecruitPanel.svelte");

let done: () => void;
let opened: unknown[];
beforeEach(() => {
	calls = [];
	offline = false;
	opened = [];
	crew.servers = [{ key: HOST, name: "box", ok: true, crewmates: [] }];
	spyOn(crewNav, "openChat").mockImplementation(async (...a) => void opened.push(a));
});
// `crewNav` is a singleton every later file of a run shares: its stubbed `openChat` goes back when each test ends.
afterEach(() => {
	mock.restore();
	done?.();
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
});

/** Wait for the real thing (the crewmate "types" for half a second before each question), then let Svelte paint. */
async function until_(cond: () => unknown, what: string) {
	await until(() => (flushSync(), cond()), what);
	await tick();
}
function open() {
	const target = document.createElement("div");
	document.body.append(target);
	const closed = [];
	const app = flushSync(() =>
		mount(Panel, { target, props: { seed: { hostKey: HOST }, onclose: () => closed.push(1) } }),
	);
	done = () => (unmount(app), target.remove());
	return { target, closed };
}
const button = (t: Element, text: string) =>
	[...t.querySelectorAll("button")].find((b) => b.textContent.trim().includes(text));
const type = (t: Element, text: string) => {
	const box = t.querySelector("textarea");
	box.value = text;
	box.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};

async function toOffer(target: Element, role: string, name: string) {
	for (const answer of [role, "No project yet", name, "Ask"]) {
		await until_(() => button(target, answer), answer);
		button(target, answer).click();
	}
	await until_(() => target.querySelector("[data-testid=offer-card]"), "the offer card");
}

test("a bad project shows the reason in the question and keeps the box to answer again", async () => {
	const { target } = open();
	await until_(() => button(target, "Fix failing CI"), "the role question");
	button(target, "Fix failing CI").click();
	await until_(() => target.textContent.includes("Which project should I work on?"), "the project question");

	type(target, "/srv/nowhere");
	target.querySelector(".send").click();
	await until_(() => target.querySelector("[role=alert]"), "the reason");

	expect(target.querySelector("[role=alert]").textContent).toContain("/srv/nowhere");
	expect(target.textContent, "the question is still there").toContain("Which project should I work on?");
	expect(target.querySelector("textarea"), "and the box to answer in").not.toBeNull();
	expect(calls).not.toContain("crewmate_create");
}, 20_000);

test("Recruit on the offer card creates the crewmate once; before that nothing exists", async () => {
	const { target } = open();
	await toOffer(target, "Fix failing CI", "Chopper");

	expect(target.querySelector("[data-testid=offer-card]")).not.toBeNull();
	expect(calls).not.toContain("crewmate_create");

	button(target, "Recruit").click();
	await until_(() => opened.length, "the chat opening");
	expect(calls.filter((c) => c === "crewmate_create")).toHaveLength(1);
	expect(opened).toEqual([[HOST, "new1"]]);
}, 20_000);

test("Cancel on the offer card closes the panel and creates nothing", async () => {
	const { target, closed } = open();
	await toOffer(target, "Review every PR", "Zoro");
	const cancel = [...target.querySelectorAll("[data-testid=offer-card] button")].find(
		(b) => b.textContent.trim() === "Cancel",
	);
	cancel.click();
	expect(closed).toHaveLength(1);
	expect(calls).not.toContain("crewmate_create");
}, 20_000);

// The VPN is off: the panel used to vanish and open the first-run onboarding (which can install a duplicate server).
test("an unreachable server says so in the chat with a Retry, and the panel stays", async () => {
	offline = true;
	const { target, closed } = open();
	await until_(() => target.querySelector("[role=alert]"), "the crewmate's message");
	expect(target.querySelector("[role=alert]").textContent).toContain("Operation timed out");
	expect(closed, "the panel did not close").toHaveLength(0);
	expect(document.querySelector("[data-testid=crew-onboarding]")).toBeNull();

	offline = false;
	button(target, "Retry").click();
	await until_(() => button(target, "Fix failing CI"), "the first question after the retry");
	expect(target.querySelector("[role=alert]")).toBeNull();
}, 20_000);

// The sidebar reads a failed server again by itself; the conversation waiting on it follows, without a click.
test("an unreachable server that answers again picks the conversation up by itself", async () => {
	crew.servers = [{ key: HOST, name: "box", ok: false, conn: "unreachable", crewmates: [] }];
	const { target } = open();
	await until_(() => target.querySelector("[role=alert]"), "the crewmate's message");
	crew.servers = [{ key: HOST, name: "box", ok: true, conn: "ok", crewmates: [] }];
	await until_(() => button(target, "Fix failing CI"), "the first question after the retry");
	expect(target.querySelector("[role=alert]")).toBeNull();
}, 20_000);
