// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The crew store feeding the shared moments of its crewmates (`crewLife`): what a refresh of the crew list shows about
// a task that ended. Only the Tauri boundary is fake: it answers `crewmate_list` with whatever `list` holds.
const row = (state: string, ts = 1) => ({
	id: "c1",
	name: "Pat",
	role: "",
	agent: "claude",
	approval: "ask",
	mode: "ask",
	state: state === "running" ? "working" : "idle",
	queued: 0,
	last: { text: "", state, ts },
});
let list = [row("done")];
let failing = false;

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string }) => {
		if (cmd === "crew_servers_list") return [];
		if (cmd !== "host_call") return undefined;
		if (a.cmd === "crewmate_list") {
			if (failing) throw new Error("tunnel down");
			return { crewmates: list, paused: false };
		}
		if (a.cmd === "info") return { version: "1.5.0", caps: [] };
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("./crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { crewLife } = await import("../crew/life.svelte.ts");
const { crewmateKey } = await import("../crew/crewmateKey.ts");
const { crewFace } = await import("../crew/status/crewFace.ts");
const key = crewmateKey("", "c1");

beforeAll(async () => {
	await crew.init();
});
beforeEach(async () => {
	crewLife.setCelebrations(true);
	failing = false;
	list = [row("done")];
	await crew.refreshHost("");
});
afterEach(() => crewLife.ack(key)); // forgives a sheepish face between tests

describe("the crew list refresh and the crewmate's moments", () => {
	test("a task seen going from running to done is one celebration, and the next read of it is none", async () => {
		list = [row("running", 2)];
		await crew.refreshHost("");
		expect(crewLife.cheerOf(key)).toBe(0);
		list = [row("done", 2)];
		await crew.refreshHost("");
		expect(crewLife.cheerOf(key)).toBe(1);
		await crew.refreshHost("");
		expect(crewLife.cheerOf(key)).toBe(1);
	});

	test("an ended task the list shows when it first arrives is no celebration", async () => {
		const cheers = crewLife.cheerOf(key);
		await crew.init();
		expect(crewLife.cheerOf(key)).toBe(cheers);
		expect(crewLife.sheepishOf(key)).toBe(false);
	});

	test("what ended while the server could not be reached is not replayed once it answers again", async () => {
		list = [row("running", 3)];
		await crew.refreshHost("");
		failing = true;
		await crew.refreshHost("");
		failing = false;
		const before = crewLife.cheerOf(key);
		list = [row("done", 3)];
		await crew.refreshHost("");
		expect(crewLife.cheerOf(key)).toBe(before);
	});

	test("a failed task makes it sheepish until the person sends something; the switch does not hide a failure", async () => {
		crewLife.setCelebrations(false);
		const cheers = crewLife.cheerOf(key);
		list = [row("running", 4)];
		await crew.refreshHost("");
		list = [row("failed", 4)];
		await crew.refreshHost("");
		expect(crewLife.sheepishOf(key)).toBe(true);
		expect(crewLife.cheerOf(key)).toBe(cheers);
		const face = () => crewFace("", crew.servers[0].crewmates[0], { kind: "idle" });
		expect(face().state).toBe("failed");
		crewLife.ack(key);
		expect(crewLife.sheepishOf(key)).toBe(false);
		expect(face().state).toBe("idle");
	});

	test("with the Celebrations switch off a task that ends well changes nothing", async () => {
		crewLife.setCelebrations(false);
		const cheers = crewLife.cheerOf(key);
		list = [row("running", 5)];
		await crew.refreshHost("");
		list = [row("done", 5)];
		await crew.refreshHost("");
		expect(crewLife.cheerOf(key)).toBe(cheers);
	});

	test("the send signal is one per crewmate, read by every face of it", () => {
		const n = crewLife.ackOf(key);
		crewLife.ack(key);
		expect(crewLife.ackOf(key)).toBe(n + 1);
		expect(crewLife.ackOf(crewmateKey("ssh:other", "c1"))).toBe(0);
	});

	test("the switch is kept on this computer, in no language", () => {
		crewLife.setCelebrations(false);
		expect(localStorage.getItem("atlas.crewCelebrations")).toBe("off");
		crewLife.setCelebrations(true);
		expect(localStorage.getItem("atlas.crewCelebrations")).toBe("on");
	});
});
