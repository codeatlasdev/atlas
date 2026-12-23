// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// #1245: a crew server that is being updated said "Can't reach". hostd announces it (`hostd_upgrading`, `info.upgrading`);
// the desktop says "Updating" for that window only, holds what is sent, and leaves by itself. Only Tauri is fake.
const KEY = "ssh:atlas-crew@box";
let down = false;
let upgrading: { wait_s: number } | undefined;
let sent: string[] = [];
let onEvent: (e: { payload: unknown }) => void = () => {};

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list") return [{ host: "atlas-crew@box", name: "atlas-crew@box" }];
		if (cmd !== "host_call") return undefined;
		if (a.args.host !== KEY) return {};
		if (down) throw new Error("connection reset");
		if (a.cmd === "crewmate_list") return { crewmates: [] };
		if (a.cmd === "info") return { caps: [], ...(upgrading ? { upgrading } : {}) };
		if (a.cmd === "crewmate_task") sent.push(String(a.args.prompt));
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name: string, f: (e: { payload: unknown }) => void) => {
		if (name === "host://event") onEvent = f;
		return () => {};
	},
}));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("./crew.svelte.ts");
const { presenceOf } = await import("#lib/crew/status/presence.ts");
const { until } = await import("../../../test/until.ts");

const conn = () => crew.connOf(crew.servers.find((h) => h.key === KEY)!);
const announce = (wait_s: number) => {
	upgrading = { wait_s };
	onEvent({ payload: { ev: "hostd_upgrading", host: KEY, wait_s } });
};

async function connected() {
	await crew.init();
	await until(() => conn() === "ok", "the server answers");
}

afterEach(() => {
	crew.dispose();
	down = false;
	upgrading = undefined;
	sent = [];
});

test("an announced update says Updating through the restart, holds what is sent, and ends by itself", async () => {
	await connected();
	announce(120);
	await until(() => conn() === "updating", "updating");
	// The daemon going down still answers: not over yet.
	await crew.refreshHost(KEY);
	expect(conn()).toBe("updating");
	down = true;
	await crew.refreshHost(KEY);
	expect(conn()).toBe("updating");
	const send = crew.sendTask("fix it", [], false, false, { hostKey: KEY, crewmateId: "c1" });
	await Bun.sleep(20);
	expect(sent).toEqual([]);
	down = false;
	upgrading = undefined;
	await crew.refreshHost(KEY);
	expect(conn()).toBe("ok");
	await send;
	expect(sent).toEqual(["fix it"]);
});

test("a server that does not come back within the window is out of reach", async () => {
	await connected();
	const timers: (() => void)[] = [];
	const real = globalThis.setTimeout;
	const spy = spyOn(globalThis, "setTimeout").mockImplementation((fn, ms, ...rest) => {
		if (ms === 120_000) {
			timers.push(fn);
			return 0;
		}
		return real(fn, ms, ...rest);
	});
	try {
		announce(120);
		down = true;
		await crew.refreshHost(KEY);
		expect(conn()).toBe("updating");
		timers[0]();
		await until(() => conn() === "unreachable", "out of reach");
		await crew.whenUpdated(KEY);
	} finally {
		spy.mockRestore();
	}
});

test("a desktop that connects during the window learns it from info", async () => {
	upgrading = { wait_s: 90 };
	await crew.init();
	await until(() => conn() === "updating", "updating");
});

test("a server that announced nothing is out of reach, never updating", async () => {
	await connected();
	down = true;
	await crew.refreshHost(KEY);
	expect(conn()).toBe("unreachable");
});

test("a crewmate of a server being updated is marked updating, not offline", () => {
	expect(presenceOf({ state: "idle", serverOk: false, serverUpdating: true })).toEqual({ kind: "updating" });
	expect(presenceOf({ state: "idle", serverOk: false })).toEqual({ kind: "offline" });
});
