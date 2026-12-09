// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import fixture from "../../../../../testdata/crew/knowledge_list.json" with { type: "json" };

// The owner's side of organization memory (#699) against the real `CrewKnowledge` and the real `hostCall`: only the
// Tauri boundary is scripted, and hostd answers with the `knowledge_list` its own serializer wrote. What is checked is
// what a person sees: a server without the capability shows nothing and is never asked for records, a decision is one
// command followed by a fresh read, a refusal leaves the list as it was, and of two overlapping reads the newest wins.
type Call = { cmd: string; args: Record<string, unknown> };
let calls: Call[];
let caps: string[];
let hostd: Record<string, (args: Record<string, unknown>) => unknown>;

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown>) => {
		if (cmd !== "host_call") return null;
		calls.push({ cmd: args.cmd, args: args.args });
		return hostd[args.cmd](args.args);
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
const { CrewKnowledge } = await import("./knowledge.svelte.ts");

const names = () => calls.map((c) => c.cmd);

beforeEach(() => {
	calls = [];
	caps = ["crew", "crew_knowledge"];
	hostd = {
		info: () => ({ caps }),
		knowledge_list: () => fixture,
		knowledge_decide: () => ({}),
		knowledge_update: () => ({}),
		knowledge_add: () => ({}),
		knowledge_policy_set: () => ({}),
	};
});

describe("a crew server's organization memory in Settings", () => {
	test("reads the capability once, then the records", async () => {
		const k = new CrewKnowledge("ssh:srv");
		await k.load();
		expect(k.supported).toBe(true);
		expect(k.data.records).toHaveLength(3);
		await k.load();
		expect(names()).toEqual(["info", "knowledge_list", "knowledge_list"]);
		expect(calls[1].args).toEqual({ host: "ssh:srv", limit: 500 });
	});

	test("a server without the capability is never asked for records and shows nothing", async () => {
		caps = ["crew"];
		const k = new CrewKnowledge("ssh:old");
		await k.load();
		expect(k.supported).toBe(false);
		expect(k.data).toBeNull();
		expect(names()).toEqual(["info"]);
	});

	test("a decision is one command and then a fresh read", async () => {
		const k = new CrewKnowledge("ssh:srv");
		await k.load();
		calls.length = 0;
		expect(await k.decide("record-1", "approve")).toBe(true);
		expect(names()).toEqual(["knowledge_decide", "knowledge_list"]);
		expect(calls[0].args).toEqual({ host: "ssh:srv", id: "record-1", action: "approve" });
		calls.length = 0;
		await k.rewrite("record-1", "a new text");
		expect(calls[0]).toEqual({
			cmd: "knowledge_update",
			args: { host: "ssh:srv", id: "record-1", text: "a new text" },
		});
		calls.length = 0;
		await k.setPolicy({ write: { crew: "allow" } });
		expect(calls[0].args).toEqual({ host: "ssh:srv", write: { crew: "allow" } });
	});

	test("a refusal says no, reads nothing again and leaves the list as it was", async () => {
		const k = new CrewKnowledge("ssh:srv");
		await k.load();
		const before = k.data;
		hostd.knowledge_decide = () => {
			throw {
				code: "crew.knowledge.not_found",
				args: { id: "gone" },
				message: "knowledge record gone not found",
			};
		};
		calls.length = 0;
		expect(await k.decide("gone", "retract")).toBe(false);
		expect(names()).toEqual(["knowledge_decide"]);
		expect(k.data).toBe(before);
		expect(k.busy).toBe(false);
	});

	test("of two overlapping reads only the newest answers", async () => {
		const k = new CrewKnowledge("ssh:srv");
		await k.load();
		const slow = new Promise((r) => setTimeout(() => r({ ...fixture, records: [] }), 30));
		let n = 0;
		hostd.knowledge_list = () => (++n === 1 ? slow : fixture);
		const first = k.load();
		const second = k.load();
		await Promise.all([first, second]);
		expect(k.data.records).toHaveLength(3);
	});
});
