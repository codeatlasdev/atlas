// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// A crew server this computer joined with a code, in the store: how it is listed and keyed, what its device may do,
// what happens when the owner removes it, and that the ssh-only actions say they are the owner's. Only the Tauri
// boundary is fake; the shapes it answers are what `crew.rs` and `crew_iroh.rs` serialize.
const NODE = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
const IROH = `iroh:${NODE}`;
let listeners: Record<string, (e: { payload: unknown }) => void> = {};
let calls: { cmd: string; args: Record<string, unknown> }[] = [];
let device: unknown = { scopes: ["read"], name: "Atlas Desktop on test", kind: "desktop" };
let leftWhileClosed: unknown[] = [];

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: Record<string, unknown>) => {
		calls.push({ cmd, args: a });
		if (cmd === "crew_servers_list")
			return [
				{ host: "atlas-crew@box", name: "box" },
				{ host: NODE, name: "Ship", transport: "iroh", iroh: { node: NODE } },
			];
		if (cmd === "crew_servers_device") return device;
		if (cmd === "crew_servers_take_removed") return leftWhileClosed;
		if (cmd === "crew_servers_join") return { key: IROH, name: "Ship", already: false };
		if (cmd === "host_call") return a.cmd === "crewmate_list" ? { crewmates: [], paused: false } : {};
		return undefined;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name: string, fn: (e: { payload: unknown }) => void) => {
		listeners[name] = fn;
		return () => delete listeners[name];
	},
}));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("../../stores/crew.svelte.ts");
const { until } = await import("../../../../test/until.ts");

beforeEach(() => localStorage.clear());
afterEach(() => {
	crew.dispose();
	listeners = {};
	calls = [];
	leftWhileClosed = [];
});

test("an iroh server is keyed by its node id next to the ssh one, and its device record is read", async () => {
	await crew.init();
	expect(crew.servers.map((h) => h.key)).toEqual(["", "ssh:atlas-crew@box", IROH]);
	await until(() => crew.servers.find((h) => h.key === IROH)?.device !== undefined, "the device record");
	expect(crew.servers.find((h) => h.key === IROH).device.scopes).toEqual(["read"]);
	expect(crew.isJoined(IROH)).toBe(true);
	expect(crew.isJoined("ssh:atlas-crew@box")).toBe(false);
	expect(crew.isJoined("")).toBe(false);
});

test("what the device lacks is off with a reason that names the permission; ssh and unread records are not limited", async () => {
	await crew.init();
	await until(() => crew.servers.find((h) => h.key === IROH)?.device !== undefined, "the device record");
	expect(crew.scopeReason(IROH, "read")).toBeNull();
	expect(crew.scopeReason(IROH, "act")).toContain("making changes");
	expect(crew.scopeReason(IROH, "approve")).toContain("answering approvals");
	expect(crew.scopeReason("ssh:atlas-crew@box", "act")).toBeNull();
	// The owner widens it: the push of the new record is what the screen reads.
	listeners["crew://device"]({ payload: { host: IROH, device: { scopes: ["read", "act"] } } });
	expect(crew.scopeReason(IROH, "act")).toBeNull();
	expect(crew.scopeReason(IROH, "approve")).not.toBeNull();
});

test("install, update and browsers are the owner's on a joined server, and the reason names the server", async () => {
	await crew.init();
	expect(crew.ownerOnlyReason("ssh:atlas-crew@box")).toBeNull();
	const why = crew.ownerOnlyReason(IROH);
	expect(why).toContain("Ship");
	expect(why).toContain("owner");
});

test("a server that removed this computer leaves the list, and the selection with it", async () => {
	await crew.init();
	crew.selected = { hostKey: IROH, crewmateId: "c1", hostName: "Ship" };
	listeners["crew://removed"]({ payload: { host: IROH, name: "Ship" } });
	expect(crew.servers.some((h) => h.key === IROH)).toBe(false);
	expect(crew.selected).toBeNull();
	// The other servers stay.
	expect(crew.servers.some((h) => h.key === "ssh:atlas-crew@box")).toBe(true);
});

test("a removal that happened while the app was closed is applied at start", async () => {
	leftWhileClosed = [{ host: IROH, name: "Ship" }];
	await crew.init();
	await until(() => !crew.servers.some((h) => h.key === IROH), "the removal learned at start");
});

test("joining adds the server under its key and reads its crewmates; a repeat does not add a second entry", async () => {
	await crew.init();
	listeners["crew://removed"]({ payload: { host: IROH, name: "Ship" } });
	expect(crew.servers.some((h) => h.key === IROH)).toBe(false);
	calls = [];
	const joined = await crew.joinServer(" atlas-mobile://pair?node=x&code=012345 ", undefined, " ");
	expect(joined.key).toBe(IROH);
	expect(crew.servers.filter((h) => h.key === IROH)).toHaveLength(1);
	// The input goes to the shell as typed, the empty name and server id as none.
	expect(calls.find((c) => c.cmd === "crew_servers_join").args).toEqual({
		input: " atlas-mobile://pair?node=x&code=012345 ",
		node: null,
		name: null,
	});
	await crew.joinServer("atlas-mobile://pair?node=x&code=012345");
	expect(crew.servers.filter((h) => h.key === IROH)).toHaveLength(1);
});

test("removing a joined server asks the shell with its node id, not its key", async () => {
	await crew.init();
	calls = [];
	await crew.removeServer(IROH);
	expect(calls.find((c) => c.cmd === "crew_servers_remove").args).toEqual({ host: NODE });
});
