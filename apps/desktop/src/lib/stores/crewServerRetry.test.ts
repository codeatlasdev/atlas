// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// A crew server that is still connecting (its tunnel is coming up) fails its first `crewmate_list` with "try again in a few
// seconds", and the sidebar kept saying "Can't reach <server>" with Retry until a person pressed it: nothing read the
// server again. It is read again by itself, with growing delays, and a late answer of an older read cannot bring the row
// back over a server that already answered. Only the Tauri boundary is fake.
const KEY = "ssh:atlas-crew@box";
const row = {
	id: "c1",
	name: "Pat",
	role: "",
	agent: "claude",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
};
/** Each `crewmate_list` call waits here for the test to answer it. */
let reads: { resolve: (v: unknown) => void; reject: (e: Error) => void }[] = [];

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list") return [{ host: "atlas-crew@box", name: "atlas-crew@box" }];
		if (cmd !== "host_call") return undefined;
		if (a.cmd === "crewmate_list" && a.args.host === KEY) {
			return new Promise((resolve, reject) => reads.push({ resolve, reject }));
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew, retryDelayMs } = await import("./crew.svelte.ts");
const { until } = await import("../../../test/until.ts");

const server = () => crew.servers.find((h) => h.key === KEY);
const connecting = new Error(`${KEY} is still connecting; try again in a few seconds`);

afterEach(() => {
	crew.dispose();
	reads = [];
});

/** Start a read of the server and wait until the store has asked for it. */
async function read() {
	const before = reads.length;
	const p = crew.refreshHost(KEY);
	await until(() => reads.length === before + 1, "the list is asked");
	return { p, call: reads[before] };
}

test("a server that was still connecting is read again by itself and the can't-reach state clears", async () => {
	const timers: { fn: () => void; ms: number }[] = [];
	const real = globalThis.setTimeout;
	const spy = spyOn(globalThis, "setTimeout").mockImplementation((fn, ms, ...rest) => {
		// Only the store's own retry: a poll or a toast another file of this worker left running also sets timers.
		if (new Error().stack.includes("scheduleRefresh")) {
			timers.push({ fn, ms });
			return 0;
		}
		return real(fn, ms, ...rest);
	});
	try {
		crew.servers = [{ key: KEY, name: "box", crewmates: [], ok: true }];
		const first = await read();
		first.call.reject(connecting);
		await first.p;
		expect(server().ok).toBe(false);
		expect(server().error).toContain("still connecting");
		// Nobody pressed Retry: the store scheduled the next read itself, a couple of seconds out.
		expect(timers.map((t) => t.ms)).toEqual([retryDelayMs(0)]);

		timers[0].fn();
		await until(() => reads.length === 2, "the retry reads the list");
		reads[1].resolve({ crewmates: [row] });
		await until(() => server().ok, "the server is ok again");
		expect(server().error).toBeUndefined();
		expect(server().crewmates.map((c) => c.name)).toEqual(["Pat"]);
		// It answered: no further retry is waiting.
		expect(timers).toHaveLength(1);
	} finally {
		spy.mockRestore();
	}
});

test("a server that keeps failing is read again less and less often, never beyond half a minute", () => {
	expect([0, 1, 2, 3, 4, 5, 20].map(retryDelayMs)).toEqual([
		2000, 4000, 8000, 16_000, 30_000, 30_000, 30_000,
	]);
});

test("a failure that lands after a newer read succeeded does not bring the can't-reach state back", async () => {
	crew.servers = [{ key: KEY, name: "box", crewmates: [], ok: true }];
	const older = await read();
	const newer = await read();
	newer.call.resolve({ crewmates: [row] });
	await newer.p;
	expect(server().ok).toBe(true);
	older.call.reject(connecting);
	await older.p;
	expect(server().ok).toBe(true);
	expect(server().error).toBeUndefined();
	expect(server().crewmates).toHaveLength(1);
});

test("a read still in flight when the store is disposed fails without scheduling a retry that outlives it", async () => {
	crew.servers = [{ key: KEY, name: "box", crewmates: [], ok: true }];
	const inFlight = await read();
	crew.dispose();
	inFlight.call.reject(connecting);
	await inFlight.p;
	expect(crew.pendingTimers()).toBe(0);
});

test("a read that finishes after its server was removed writes nothing", async () => {
	crew.servers = [{ key: KEY, name: "box", crewmates: [], ok: true }];
	const pending = await read();
	crew.servers = [];
	pending.call.reject(connecting);
	await pending.p;
	expect(crew.servers).toEqual([]);
});
