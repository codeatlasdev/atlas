// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The phones of one crew server, against the real `CrewDevices`. Only the Tauri boundary is stubbed: hostd's
// `mobile_*` commands answer from a list the test edits, and every call is recorded with the `host` it was routed to.
const HOST = "ssh:atlas-crew@srv";
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let devices: unknown[] = [];
let noList = false;
let down = false;
let revokeFails = new Set<string>();
const phone = (node_id: string, over = {}) => ({
	node_id,
	name: "Atlas Mobile",
	paired_at: 100,
	scopes: ["read", "act", "approve", "term_read", "term_write"],
	revoked: false,
	connected: false,
	...over,
});
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown>) => {
		if (cmd !== "host_call") return {};
		calls.push({ cmd: args.cmd, args: args.args });
		if (down) throw "ssh: connection refused";
		switch (args.cmd) {
			case "mobile_devices":
				return noList ? {} : { devices };
			case "mobile_pair_start":
				return {
					node_id: "srv",
					code: "123456",
					expires_in_s: 120,
					addrs: [],
					relay_url: null,
					hostname: "srv",
				};
			case "mobile_revoke": {
				if (revokeFails.has(args.args.node_id)) throw "boom";
				devices = devices.map((d) => (d.node_id === args.args.node_id ? { ...d, revoked: true } : d));
				return {};
			}
			case "mobile_rename":
				devices = devices.map((d) => (d.node_id === args.args.node_id ? { ...d, name: args.args.name } : d));
				return {};
			case "mobile_set_scopes":
				devices = devices.map((d) =>
					d.node_id === args.args.node_id ? { ...d, scopes: args.args.scopes } : d,
				);
				return {};
		}
		return {};
	},
}));
const { CrewDevices } = await import("./crewDevices.svelte.ts");

let events: unknown[] = [];
const make = () => new CrewDevices(HOST, (e) => events.push(e));
const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd).map((c) => c.args);

beforeEach(() => {
	calls.length = 0;
	events = [];
	down = false;
	noList = false;
	revokeFails = new Set();
	devices = [phone("a", { name: "Ana's iPhone", scopes: ["read"], last_seen: 5 })];
});

describe("the phones paired with a crew server", () => {
	test("every call is routed to that server, and the list drops revoked phones", async () => {
		devices = [phone("a"), phone("b", { revoked: true })];
		const d = make();
		await d.load();
		expect(d.phones.map((p) => p.node_id)).toEqual(["a"]);
		expect(sent("mobile_devices")).toEqual([{ host: HOST }]);
		expect(d.loaded).toBe(true);
	});

	test("a reply with no list is a failed read that keeps the last list, not an empty one", async () => {
		const d = make();
		await d.load();
		noList = true;
		await d.load();
		expect(d.error).toContain("not with a list of phones");
		expect(d.phones.map((p) => p.node_id)).toEqual(["a"]);
		expect(d.stale).toBe(true);
	});

	test("a server that stops answering keeps its last list, marked as old with when it was read", async () => {
		const d = make();
		await d.load();
		const at = d.readAt;
		down = true;
		await d.load();
		expect(d.phones.map((p) => p.node_id)).toEqual(["a"]);
		expect(d.stale).toBe(true);
		expect(d.readAt).toBe(at);
		expect(d.error).toContain("connection refused");
		down = false;
		await d.load();
		expect(d.stale).toBe(false);
	});

	test("a server that never answered has no list and says so, it is not an empty list", async () => {
		down = true;
		const d = make();
		await d.load();
		expect(d.loaded).toBe(true);
		expect(d.readAt).toBeNull();
		expect(d.stale).toBe(false);
		expect(d.error).not.toBeNull();
	});

	test("a phone that pairs while a code is live ends the pairing and is announced once", async () => {
		const d = make();
		await d.load();
		await d.startPair();
		expect(d.pairing?.p.code).toBe("123456");
		devices = [...devices, phone("new")];
		await d.load();
		expect(d.pairing).toBeNull();
		expect(d.justPaired).toBe("Phone NEW");
		await d.load();
		expect(events).toEqual([{ kind: "paired", title: "Phone NEW" }]);
	});

	test("replacing: the new phone gets the old one's name and permissions, then the old one is removed", async () => {
		const d = make();
		await d.load();
		await d.startPair(d.phones[0]);
		devices = [...devices, phone("new")];
		await d.load();
		expect(sent("mobile_rename")).toEqual([{ host: HOST, node_id: "new", name: "Ana's iPhone" }]);
		expect(sent("mobile_set_scopes")).toEqual([{ host: HOST, node_id: "new", scopes: ["read"] }]);
		expect(sent("mobile_revoke")).toEqual([{ host: HOST, node_id: "a" }]);
		expect(calls.map((c) => c.cmd).filter((c) => /rename|scopes|revoke/.test(c))).toEqual([
			"mobile_rename",
			"mobile_set_scopes",
			"mobile_revoke",
		]);
		expect(events).toEqual([{ kind: "replaced", title: "Ana's iPhone", old: "Ana's iPhone" }]);
		expect(d.phones.map((p) => [p.node_id, p.name, p.scopes])).toEqual([["new", "Ana's iPhone", ["read"]]]);
		expect(d.replacing).toBeNull();
		// the pairing dialog closes on this, as it does for a plain pairing
		expect(d.justPaired).toBe("Phone NEW");
	});

	test("replacing a phone that never got a name keeps the new phone's own name", async () => {
		devices = [phone("a")];
		const d = make();
		await d.load();
		await d.startPair(d.phones[0]);
		devices = [...devices, phone("new")];
		await d.load();
		expect(sent("mobile_rename")).toEqual([]);
		expect(events).toEqual([{ kind: "replaced", title: "Phone NEW", old: "Phone A" }]);
	});

	test("if the old phone cannot be removed both are kept: a failure leaves two phones, never none", async () => {
		const d = make();
		await d.load();
		await d.startPair(d.phones[0]);
		devices = [...devices, phone("new")];
		revokeFails.add("a");
		await d.load();
		expect(events).toEqual([{ kind: "error", message: "boom" }]);
		expect(d.phones.map((p) => p.node_id).sort()).toEqual(["a", "new"]);
	});

	test("closing the dialog drops the code and the replacement: the next phone to pair replaces nothing", async () => {
		const d = make();
		await d.load();
		await d.startPair(d.phones[0]);
		d.stopPair();
		devices = [...devices, phone("new")];
		await d.load();
		expect(sent("mobile_revoke")).toEqual([]);
		expect(events).toEqual([]);
	});

	test("sign out all removes every phone of the server and counts what failed", async () => {
		devices = [phone("a"), phone("b"), phone("c")];
		revokeFails.add("b");
		const d = make();
		await d.load();
		const r = await d.signOutAll();
		expect(r).toEqual({ count: 3, failed: 1 });
		expect(
			sent("mobile_revoke")
				.map((a) => a.node_id)
				.sort(),
		).toEqual(["a", "b", "c"]);
		expect(d.phones.map((p) => p.node_id)).toEqual(["b"]);
	});
});
