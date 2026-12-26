// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import devicesFixture from "../../__fixtures__/mobile-devices.json";
import pairStartFixture from "../../__fixtures__/mobile-pair-start.json";

// A crew server's Devices block: the real block, rows and pairing card over the real replies of hostd (the mobile
// fixtures); only the IPC is a fake that answers like a crew server's hostd and can go down.
type Args = Record<string, unknown>;
const calls: { cmd: string; args: Args }[] = [];
let devices: Args[] = [];
let down = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Args }) => {
		if (cmd !== "host_call") return null;
		calls.push({ cmd: a.cmd, args: a.args });
		if (down) throw "ssh: connection refused";
		if (a.cmd === "mobile_devices") return { devices };
		if (a.cmd === "mobile_pair_start") return pairStartFixture;
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"Dialog",
	"EmptyState",
	"TextField",
	"Switch",
	"Progress",
	"Spinner",
	"CopyButton",
	"Alert",
	"Collapsible",
	"Skeleton",
	"ToggleGroup/SegmentedControl",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
);
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: DevicesBlock } = await import("./DevicesBlock.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const HOST = "ssh:atlas-crew@srv";
const [real] = devicesFixture;
const phone = (id: string, over: Args = {}) => ({ ...real, node_id: id, name: "Atlas Mobile", ...over });

let done;
beforeEach(() => {
	crew.servers = [{ key: HOST, name: "srv", crewmates: [], ok: true }];
});
afterEach(() => {
	done?.();
	done = undefined;
	calls.length = 0;
	devices = [];
	down = false;
	document.body.innerHTML = "";
});

async function settle() {
	for (let i = 0; i < 8; i++) await tick();
	flushSync();
}
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(DevicesBlock, { target, props: { hostKey: HOST, name: "srv" } }));
	done = () => (unmount(app), target.remove());
	await settle();
	return target;
}
const button = (root: ParentNode, text: string) =>
	[...root.querySelectorAll("button")].find((b) => b.textContent.trim() === text);
const titles = (t: ParentNode) =>
	[...t.querySelectorAll(".row .label")].map((l) => l.textContent.trim()).filter(Boolean);

test("this computer and the server's phones are one list, every read routed to that server", async () => {
	devices = [
		phone("a3f9c2", { connected: true }),
		phone("7c1de0", { revoked: true }),
		phone("b00b11", { name: "Ana's iPhone", last_seen: Math.floor(Date.now() / 1000) - 200 }),
	];
	const t = await render();
	expect(titles(t)).toEqual(["This computer", "Phone A3F9", "Ana's iPhone"]);
	expect(t.textContent).toContain("SSH · Connected now");
	expect(calls.filter((c) => c.cmd === "mobile_devices").every((c) => c.args.host === HOST)).toBe(true);
	// A crew server's phone folds its actions into one menu instead of a row of buttons.
	const row = [...t.querySelectorAll(".row")].find((r) => r.textContent.includes("Phone A3F9"));
	expect(row.querySelector(".control button").getAttribute("aria-label")).toBe("Actions for Phone A3F9");
	expect(t.textContent).toContain("Sign out all other devices");
});

test("no phones: one clear action, and no sign-out button for nobody", async () => {
	const t = await render();
	expect(t.textContent).toContain("Only this computer so far");
	// A row of the list, not an empty-state card inside it: the UI audit (repeated-empty) flags a group made of empty states.
	expect(t.querySelector(".ca-empty")).toBeNull();
	expect(button(t, "Add a device")).toBeTruthy();
	expect(button(t, "Sign out all other devices")).toBeUndefined();
});

test("a server that stops answering keeps the phones it listed, marked with when that was", async () => {
	devices = [phone("a3f9c2")];
	crew.servers = [{ key: HOST, name: "srv", crewmates: [], ok: true }];
	const t = await render();
	expect(titles(t)).toContain("Phone A3F9");
	down = true;
	crew.servers = [{ key: HOST, name: "srv", crewmates: [], ok: false }];
	await settle();
	expect(titles(t)).toContain("Phone A3F9");
	expect(titles(t).some((l) => l.startsWith("Last known"))).toBe(true);
	expect(t.textContent).toContain("SSH · Not connected");
	expect(button(t, "Add a device").disabled).toBe(true);
});

test("Add a device shows a code for this server; the phone that uses it closes the dialog by itself", async () => {
	const t = await render();
	button(t, "Add a device").click();
	await settle();
	const pair = document.querySelector('[data-setting="mobile-pair"]');
	expect(pair.getAttribute("data-state")).toBe("live");
	expect(pair.textContent).toContain("The phone joins this server's devices");
	expect(calls.find((c) => c.cmd === "mobile_pair_start").args).toEqual({ host: HOST });
	expect(document.querySelector("dialog").textContent).toContain("Add a device to srv");
});

// Regression (audit 1.5.0-alpha.32, L5-036): "Add a device" only ever spoke of a phone, so nothing said how to add
// your own second computer.
test("Add a device offers Computer: the link, the code, the server ID and where to paste them", async () => {
	const t = await render();
	button(t, "Add a device").click();
	await settle();
	const dialog = () => document.querySelector("dialog");
	button(dialog(), "Computer").click();
	await settle();
	expect(dialog().textContent).toContain("Join with a code or link");
	expect(dialog().textContent).toContain("012 345");
	const server = dialog().querySelector('[data-testid="pair-server-id"]');
	expect(server.textContent.trim()).toBe("NODE");
	expect(dialog().querySelector('[data-testid="pair-link"]').textContent).toContain(
		"atlas-mobile://pair?node=NODE&code=012345",
	);
	expect(dialog().textContent).not.toContain("Atlas Mobile");
});
