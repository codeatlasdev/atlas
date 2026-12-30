// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// What both screens of a pairing say: the characters to compare, and a code that too many wrong tries ended. The real
// screens and the kit's real dialog and buttons; the events are the desktop shell's.
let calls: string[] = [];
const hearers: Record<string, ((e: { payload: unknown }) => void)[]> = {};
const emit = (event, payload) => (hearers[event] ?? []).forEach((f) => f({ payload }));
const pair = {
	node_id: "ab".repeat(32),
	code: "012345",
	expires_in_s: 120,
	addrs: [],
	relay_url: null,
	hostname: "ship",
};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: (cmd, a) => {
		const name = cmd === "host_call" ? a.cmd : cmd;
		calls.push(name);
		if (name === "computer_add") return new Promise(() => {});
		if (name === "computer_share")
			return Promise.resolve({
				code: "atlas-computer://x",
				short_code: "K7QF2-M9XTP",
				expires_at: Date.now() + 600_000,
			});
		if (name === "mobile_pair_start") return Promise.resolve(pair);
		if (name === "mobile_devices") return Promise.resolve({ devices: [] });
		if (["computers_list", "computer_access", "ssh_config_hosts"].includes(name)) return Promise.resolve([]);
		return Promise.resolve({});
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (event, f) => {
		(hearers[event] ??= []).push(f);
		return () => (hearers[event] = hearers[event].filter((x) => x !== f));
	},
}));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Dialog", "Button", "TextField", "Alert", "Spinner", "CopyButton", "SegmentedControl");

const { flushSync, mount, unmount } = await import("svelte");
const { default: ComputerRequest } = await import("#lib/computers/ComputerRequest.svelte");
const { default: MyComputers, page } = await import("#lib/place/MyComputers.svelte");
const { default: MobileSettings } = await import("#lib/components/MobileSettings.svelte");
const { default: DevicesBlock } = await import("#lib/crew/settings/DevicesBlock.svelte");
const { computers } = await import("#lib/computers/computers.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { until } = await import("../../../../test/until.ts");

let undo: (() => void)[] = [];
function show(component, props = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	undo.push(() => (unmount(app), target.remove()));
	return target;
}
afterEach(() => {
	undo.splice(0).forEach((f) => f());
	document.body.innerHTML = "";
	calls = [];
	computers.requests = [];
	Object.assign(page, {
		addOpen: false,
		codeOpen: false,
		target: "",
		share: null,
		adding: null,
		ended: false,
	});
});
const says = (text) => document.body.textContent.includes(text);
const button = (text) =>
	[...document.querySelectorAll("button")].find((b) => b.textContent.trim().includes(text));

test("the side that says yes shows the characters of who asks, in the row of the Allow button", async () => {
	computers.requests = [{ request: "r1", name: "box", os: "linux", tail: "9f3a1c" }];
	show(ComputerRequest);
	await until(() => says("Check that both screens show 9f3a1c"));
	const line = [...document.querySelectorAll("*")].find(
		(e) => e.textContent.trim() === "Check that both screens show 9f3a1c",
	);
	expect(line.parentElement.textContent).toContain("Allow");
});

test("the side that asks shows the same characters while it waits for the yes", async () => {
	page.addOpen = true;
	page.target = "K7QF2-M9XTP";
	show(MyComputers);
	await until(() => !!button("Add"));
	document.querySelector("form").dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
	await until(() => !!page.adding && !!hearers["computers://progress"]);
	expect(says("Check that both screens show")).toBe(false);
	emit("computers://progress", { target: "K7QF2-M9XTP", step: "pair", done: false, tail: "9f3a1c" });
	await until(() => says("Check that both screens show 9f3a1c"));
});

test("a shared code that too many tries ended says so in its place, with one button for a new one", async () => {
	page.codeOpen = true;
	page.share = { code: "atlas-computer://x", short_code: "K7QF2-M9XTP", expires_at: Date.now() + 600_000 };
	show(MyComputers);
	await until(
		() => !!document.querySelector('[data-testid="short-code"]') && !!hearers["computers://share_ended"],
	);
	emit("computers://share_ended", { reason: "tries" });
	await until(() => says("Too many wrong tries"));
	expect(document.querySelector('[data-testid="short-code"]')).toBeNull();
	button("New code").click();
	await until(() => !!document.querySelector('[data-testid="short-code"]'));
	expect(says("Too many wrong tries")).toBe(false);
	expect(calls).toContain("computer_share");
});

test("the phone screen says when too many tries ended its code; a computer's ending is not its own", async () => {
	show(MobileSettings);
	await until(() => !!button("Show pairing code") && !!hearers["host://event"]);
	button("Show pairing code").click();
	await until(() => says("012 345"));
	emit("host://event", { ev: "pairing_ended", kind: "computer", reason: "tries" });
	flushSync();
	expect(says("012 345")).toBe(true);
	emit("host://event", { ev: "pairing_ended", kind: "pair", reason: "tries" });
	await until(() => says("Too many wrong tries"));
	expect(says("012 345")).toBe(false);
	button("New code").click();
	await until(() => says("012 345"));
});

test("a crew server's device dialog says the same, for a phone and for a computer", async () => {
	crew.servers = [{ key: "ssh:me@ship", name: "ship", ok: true, conn: "ok", crewmates: [] }];
	show(DevicesBlock, { hostKey: "ssh:me@ship", name: "ship" });
	await until(() => !!button("Add a device") && !button("Add a device").disabled);
	button("Add a device").click();
	await until(() => says("012 345") && !!hearers["host://event"]);
	emit("host://event", { ev: "pairing_ended", kind: "pair", reason: "tries", host: "ssh:me@ship" });
	await until(() => says("Too many wrong tries"));
	button("Computer").click();
	flushSync();
	expect(says("Too many wrong tries")).toBe(true);
	button("New code").click();
	await until(() => !!document.querySelector('[data-testid="pair-server-id"]'));
	expect(says("Too many wrong tries")).toBe(false);
});

test("with a code of this computer and one of a crew server on screen, one ending clears only its own", async () => {
	crew.servers = [{ key: "ssh:me@ship", name: "ship", ok: true, conn: "ok", crewmates: [] }];
	const phone = show(MobileSettings);
	const server = show(DevicesBlock, { hostKey: "ssh:me@ship", name: "ship" });
	await until(
		() => !!button("Show pairing code") && !!button("Add a device") && !button("Add a device").disabled,
	);
	button("Show pairing code").click();
	button("Add a device").click();
	// The dialog is drawn outside its block: what is not in the phone screen is the server's.
	const dialog = () => document.querySelector("[role=dialog]");
	const shows = (el, text) => !!el?.textContent.includes(text);
	await until(
		() => shows(phone, "012 345") && shows(dialog(), "012 345") && hearers["host://event"]?.length >= 2,
	);
	// The shell names the server of each push, this computer being "local".
	emit("host://event", { ev: "pairing_ended", kind: "pair", reason: "tries", host: "ssh:me@ship" });
	await until(() => shows(dialog(), "Too many wrong tries"));
	expect(shows(phone, "012 345")).toBe(true);
	expect(shows(phone, "Too many wrong tries")).toBe(false);
	// The phone screen's live card has a "New code" button of its own.
	[...dialog().querySelectorAll("button")].find((b) => b.textContent.trim() === "New code").click();
	await until(() => shows(dialog(), "012 345"));
	emit("host://event", { ev: "pairing_ended", kind: "pair", reason: "tries", host: "local" });
	await until(() => shows(phone, "Too many wrong tries"));
	expect(shows(dialog(), "012 345")).toBe(true);
});
