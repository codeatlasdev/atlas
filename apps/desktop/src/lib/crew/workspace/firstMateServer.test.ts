// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterAll, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// The first mate lives on the crew server (#1259): the sidebar's hero and the menu read `first_mate` of `crewmate_list`, a choice
// is `crewmate_set_first_mate`, and a pin this computer kept before is handed to the server once. Only the Tauri boundary is
// fake: a crew server that keeps one mark per group (and one for the crewmates in no group) the way hostd does, and `old`, a
// server from before the capability that knows nothing of it.
// The real replies of hostd: the list names the first mate and omits the key on the others.
const real = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/first_mate.json"), "utf8"),
);
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
const group: Record<string, string | undefined> = { a: undefined, b: undefined, g1: "grp", g2: "grp" };
let marks: Record<string, string> = {};
let refuse = false;
// The list is the real reply of hostd instead of the made-up crew.
let realList = false;
const entry = (id: string, key: string) => ({
	id,
	name: `Crew ${id}`,
	role: "",
	agent: "omp",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
	status: "active",
	...(group[id] ? { group: group[id] } : {}),
	...(key === "ssh:new" && marks[group[id] ?? ""] === id ? { first_mate: true } : {}),
});

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list")
			return [
				{ host: "new", name: "New" },
				{ host: "old", name: "Old" },
			];
		if (cmd !== "host_call") return undefined;
		calls.push({ cmd: a.cmd, args: a.args });
		const key = a.args.host as string;
		switch (a.cmd) {
			case "info":
				return {
					version: "1.5.0",
					caps: key === "ssh:new" ? ["pty_attach_raw", "crewmate_status", "first_mate"] : ["pty_attach_raw"],
				};
			case "crewmate_list":
				if (realList)
					return {
						crewmates: real.crewmate_list.map((c) => ({
							role: "",
							agent: "omp",
							approval: "ask",
							mode: "ask",
							state: "idle",
							queued: 0,
							status: "active",
							...c,
						})),
						paused: false,
					};
				return { crewmates: ["a", "b", "g1", "g2"].map((id) => entry(id, key)), paused: false };
			case "crewmate_set_first_mate": {
				if (refuse) throw new Error("only the owner can choose the first mate");
				const id = a.args.id as string | null;
				const scope = id ? (group[id] ?? "") : ((a.args.group as string | null) ?? "");
				if (id) marks[scope] = id;
				else delete marks[scope];
				return { first_mate: id, group: scope || null };
			}
			case "group_list":
				return { groups: [] };
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("#lib/stores/crew.svelte.ts");
const { firstMate } = await import("./firstMate.svelte.ts");
const { until } = await import("../../../../test/until.ts");

const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd);

beforeAll(async () => {
	await crew.init();
	await until(() => crew.servers.every((h) => h.firstMateCap !== undefined), "the capabilities are read");
});
// The pins written here are remembered on this computer: the next file starts with none.
afterAll(() => localStorage.clear());
beforeEach(async () => {
	localStorage.clear();
	firstMate.reload();
	calls.length = 0;
	marks = {};
	refuse = false;
	realList = false;
	await crew.refreshHost("ssh:new");
});

describe("the server decides who is the first mate", () => {
	test("the hero is the crewmate the server marks, whatever this computer pinned", async () => {
		marks[""] = "b";
		localStorage.setItem("crew:favorite", JSON.stringify({ "ssh:new": "a" }));
		firstMate.reload();
		await crew.refreshHost("ssh:new");
		expect(firstMate.hero.crewmate.id).toBe("b");
		expect(firstMate.is("ssh:new", "b")).toBe(true);
		expect(firstMate.is("ssh:new", "a")).toBe(false);
	});

	test("a server with nobody marked has no hero: nobody is called the first mate for being first in the list", () => {
		expect(crew.servers.find((h) => h.key === "ssh:new").firstMateCap).toBe(true);
		expect(firstMate.hero?.hostKey).not.toBe("ssh:new");
	});

	test("making one sends the choice to its server and the list shows it; choosing it again takes it off its group", async () => {
		await firstMate.toggle("ssh:new", "g1");
		expect(sent("crewmate_set_first_mate")).toEqual([
			{ cmd: "crewmate_set_first_mate", args: { host: "ssh:new", id: "g1" } },
		]);
		expect(firstMate.is("ssh:new", "g1")).toBe(true);
		expect(firstMate.is("ssh:new", "g2")).toBe(false);
		// A group's first mate does not unseat the one of the crewmates in no group.
		await firstMate.toggle("ssh:new", "a");
		expect(firstMate.is("ssh:new", "a")).toBe(true);
		expect(firstMate.is("ssh:new", "g1")).toBe(true);
		calls.length = 0;
		await firstMate.toggle("ssh:new", "g1");
		expect(sent("crewmate_set_first_mate")[0].args).toEqual({ host: "ssh:new", id: null, group: "grp" });
		expect(firstMate.is("ssh:new", "g1")).toBe(false);
		expect(firstMate.is("ssh:new", "a")).toBe(true);
	});

	test("a refusal rejects, and nothing shows as chosen", async () => {
		refuse = true;
		await expect(firstMate.toggle("ssh:new", "b")).rejects.toThrow("only the owner");
		expect(firstMate.is("ssh:new", "b")).toBe(false);
	});

	test("a server from before the capability keeps the pin of this computer", async () => {
		const old = crew.servers.find((h) => h.key === "ssh:old");
		expect(old.firstMateCap).toBe(false);
		await firstMate.toggle("ssh:old", "b");
		expect(sent("crewmate_set_first_mate")).toEqual([]);
		expect(JSON.parse(localStorage.getItem("crew:favorite"))).toEqual({ "ssh:old": "b" });
		expect(firstMate.is("ssh:old", "b")).toBe(true);
	});
});

describe("the real reply of hostd", () => {
	test("the crewmate the list marks is the first mate; the entries that omit the key are not", async () => {
		realList = true;
		await crew.refreshHost("ssh:new");
		expect(firstMate.is("ssh:new", "<ana>")).toBe(true);
		expect(firstMate.is("ssh:new", "<bruno>")).toBe(false);
		expect(firstMate.is("ssh:new", "<pat>")).toBe(false);
		expect(firstMate.hero.crewmate.name).toBe("Ana");
	});

	test("choosing the first mate again takes the mark off with the key the server expects", async () => {
		realList = true;
		await crew.refreshHost("ssh:new");
		await firstMate.toggle("ssh:new", "<ana>");
		expect(sent("crewmate_set_first_mate")[0].args).toEqual({ host: "ssh:new", id: null, group: null });
	});
});

describe("the pin of this computer goes to the server once", () => {
	test("a pin for a server that has no first mate is handed over and forgotten", async () => {
		localStorage.setItem("crew:favorite", JSON.stringify({ "ssh:new": "b" }));
		firstMate.reload();
		await firstMate.adopt();
		expect(sent("crewmate_set_first_mate")).toEqual([
			{ cmd: "crewmate_set_first_mate", args: { host: "ssh:new", id: "b" } },
		]);
		expect(firstMate.is("ssh:new", "b")).toBe(true);
		expect(JSON.parse(localStorage.getItem("crew:favorite"))).toEqual({});
		calls.length = 0;
		await firstMate.adopt();
		expect(sent("crewmate_set_first_mate")).toEqual([]);
	});

	test("a server that already has a first mate keeps it: the pin is dropped, not sent", async () => {
		marks[""] = "a";
		await crew.refreshHost("ssh:new");
		localStorage.setItem("crew:favorite", JSON.stringify({ "ssh:new": "b" }));
		firstMate.reload();
		await firstMate.adopt();
		expect(sent("crewmate_set_first_mate")).toEqual([]);
		expect(firstMate.is("ssh:new", "a")).toBe(true);
		expect(JSON.parse(localStorage.getItem("crew:favorite"))).toEqual({});
	});

	test("a refusal (a role that may not choose) leaves the pin for the next time", async () => {
		refuse = true;
		localStorage.setItem("crew:favorite", JSON.stringify({ "ssh:new": "b" }));
		firstMate.reload();
		await firstMate.adopt();
		expect(JSON.parse(localStorage.getItem("crew:favorite"))).toEqual({ "ssh:new": "b" });
		expect(firstMate.is("ssh:new", "b")).toBe(false);
	});

	test("a pin for a server without the capability stays where it is", async () => {
		localStorage.setItem("crew:favorite", JSON.stringify({ "ssh:old": "b" }));
		firstMate.reload();
		await firstMate.adopt();
		expect(sent("crewmate_set_first_mate")).toEqual([]);
		expect(JSON.parse(localStorage.getItem("crew:favorite"))).toEqual({ "ssh:old": "b" });
	});
});
