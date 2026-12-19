// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterAll, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The update of a crew server, against the real `ServerUpdate` and the real `crew` store. Only the Tauri boundary is
// stubbed: `crew_server_update` streams the lines the CLI prints and then succeeds or fails the way the Rust command
// does (a string error from `ConnectError`), and hostd's `info` answers with the version it runs.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let lines: string[] = [];
let failure: unknown = null;
let infoVersion: string | null = "1.5.0-alpha.25";
let infoFailures = 0;
let lineHandler: ((e: { payload: { line: string; is_err: boolean } }) => void) | undefined;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown>) => {
		calls.push({ cmd, args });
		if (cmd === "crew_server_update") {
			for (const line of lines) lineHandler?.({ payload: { line, is_err: false } });
			if (failure) throw failure;
			infoVersion = args.rollback ? "1.5.0-alpha.25" : "1.5.0-alpha.28";
			return null;
		}
		if (cmd === "host_call" && args.cmd === "info") {
			if (infoFailures > 0) {
				infoFailures--;
				throw "hostd is not answering";
			}
			return infoVersion ? { version: infoVersion, caps: [] } : {};
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name: string, cb: typeof lineHandler) => {
		if (name === "crew://install-line") lineHandler = cb;
		return () => {};
	},
}));

const { ServerUpdate, rollbackPoints } = await import("./serverUpdate.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const HOST = "ssh:atlas-crew@srv";
const admin = { target: "ubuntu@srv", port: 2222, identity: "/k/id" };
const sleep = async () => {};
let paused: string[] = [];

function server(over = {}) {
	crew.servers = [{ key: HOST, name: "srv", admin, crewmates: [], ok: true, ...over }];
}
const make = () => new ServerUpdate(HOST, { app: () => "1.5.0-alpha.28", sleep });
const updateCall = () => calls.find((c) => c.cmd === "crew_server_update");

beforeEach(() => {
	calls.length = 0;
	lines = ["step: download", "step: swap"];
	failure = null;
	infoVersion = "1.5.0-alpha.25";
	infoFailures = 0;
	lineHandler = undefined;
	paused = [];
	delete rollbackPoints[HOST];
	server();
	crew.pauseServer = async (k: string) => void paused.push(`pause ${k}`);
	crew.resumeServer = async (k: string) => void paused.push(`resume ${k}`);
});
// The store is one object for the whole run: the stubs end with this file, or a later file's real pause is this one's.
const { pauseServer, resumeServer } = crew;
afterAll(() => {
	crew.pauseServer = pauseServer;
	crew.resumeServer = resumeServer;
});

describe("updating a crew server from the desktop", () => {
	test("goes through the server's stored admin address and key, brings it to this app's version and offers the way back", async () => {
		const u = make();
		await u.readVersion();
		expect(u.version).toBe("1.5.0-alpha.25");
		await u.run();
		expect(updateCall().args).toEqual({ target: "ubuntu@srv", port: 2222, identity: "/k/id" });
		expect(u.phase).toBe("updated");
		expect(u.endedOn).toBe("1.5.0-alpha.28");
		expect(u.version).toBe("1.5.0-alpha.28");
		expect(u.progress.done).toEqual(["fetch", "install", "check"]);
		expect(rollbackPoints[HOST]).toBe("1.5.0-alpha.25");
	});

	test("the roll back runs with --rollback, ends on the previous version and forgets the point", async () => {
		const u = make();
		rollbackPoints[HOST] = "1.5.0-alpha.25";
		await u.readVersion();
		lines = ["step: restore", "step: swap"];
		await u.run(true);
		expect(updateCall().args.rollback).toBe(true);
		expect(u.phase).toBe("updated");
		expect(u.endedOn).toBe("1.5.0-alpha.25");
		expect(rollbackPoints[HOST]).toBeUndefined();
	});

	test("a server with no admin address is not touched: the row has nothing to run", async () => {
		server({ admin: undefined });
		const u = make();
		expect(u.canRun).toBe(false);
		await u.run();
		expect(calls.filter((c) => c.cmd === "crew_server_update")).toEqual([]);
		expect(u.phase).toBe("idle");
	});

	test("an offline server cannot be updated", async () => {
		server({ ok: false });
		const u = make();
		expect(u.canRun).toBe(false);
	});

	test("exit 3 is a rollback that lost nothing: the outcome line says so, and the version read is the old one", async () => {
		lines = ["step: download", "step: swap", "outcome: rolled_back"];
		failure = { kind: "other", detail: "The new binary did not bring hostd up within 60 s", hint: null };
		const u = make();
		await u.readVersion();
		await u.run();
		expect(u.phase).toBe("rolledBack");
		expect(u.endedOn).toBe("1.5.0-alpha.25");
		expect(rollbackPoints[HOST]).toBeUndefined();
	});

	test("a rollback that also failed is its own ending, never read as an ordinary failure", async () => {
		lines = ["step: swap", "outcome: down"];
		failure = { kind: "other", detail: "hostd is down", hint: null };
		const u = make();
		await u.run();
		expect(u.phase).toBe("down");
	});

	test("another failure keeps the reason the CLI gave, and the raw log without the markers", async () => {
		lines = ["step: download", "downloading 40%"];
		failure = { kind: "unreachable", detail: "Update failed on ubuntu@srv: no space left", hint: null };
		const u = make();
		await u.run();
		expect(u.phase).toBe("failed");
		expect(u.error).toContain("no space left");
		expect(u.log).toEqual(["downloading 40%"]);
	});

	test("sudo asking for a password is asked inline, the password goes with the retry only and is dropped after it worked", async () => {
		failure = { kind: "sudo_password", detail: "sudo on ubuntu@srv asks for a password", hint: null };
		const u = make();
		await u.run();
		expect(u.needsPassword).toBe(true);
		expect(updateCall().args.sudoPassword).toBeUndefined();
		failure = null;
		u.password = "hunter2";
		calls.length = 0;
		await u.run();
		expect(updateCall().args.sudoPassword).toBe("hunter2");
		expect(u.password).toBe("");
		expect(u.needsPassword).toBe(false);
		expect(u.phase).toBe("updated");
	});

	test("pausing first pauses once, keeps the pause across the password retry and resumes when the run ends", async () => {
		failure = { kind: "sudo_password", detail: "sudo on ubuntu@srv asks for a password", hint: null };
		const u = make();
		u.pauseFirst = true;
		await u.run();
		expect(paused).toEqual(["pause " + HOST]);
		failure = null;
		u.password = "pw";
		await u.run();
		expect(paused).toEqual(["pause " + HOST, "resume " + HOST]);
	});

	test("a crew the owner paused stays paused", async () => {
		server({ paused: true });
		const u = make();
		u.pauseFirst = true;
		await u.run();
		expect(paused).toEqual([]);
	});

	test("the pause ends even when the update fails", async () => {
		failure = { kind: "other", detail: "Update failed", hint: null };
		const u = make();
		u.pauseFirst = true;
		await u.run();
		expect(paused).toEqual(["pause " + HOST, "resume " + HOST]);
	});

	test("the sheet suggests pausing only when a task is running and the owner has not paused", () => {
		const u = make();
		u.prepare();
		expect(u.pauseFirst).toBe(false);
		server({ crewmates: [{ id: "a", state: "working" }] });
		u.prepare();
		expect(u.pauseFirst).toBe(true);
		server({ paused: true, crewmates: [{ id: "a", state: "working" }] });
		u.prepare();
		expect(u.pauseFirst).toBe(false);
	});

	test("hostd takes a moment to answer after the restart: the check keeps asking, then reports what it read", async () => {
		infoFailures = 3;
		const u = make();
		await u.run();
		expect(u.phase).toBe("updated");
		expect(u.endedOn).toBe("1.5.0-alpha.28");
		expect(calls.filter((c) => c.cmd === "host_call" && c.args.cmd === "info").length).toBe(4);
	});

	test("an unreadable version is a row state, not a crash", async () => {
		infoVersion = null;
		const u = make();
		expect(await u.readVersion()).toBeNull();
		expect(u.versionError).toBe(true);
	});
});
