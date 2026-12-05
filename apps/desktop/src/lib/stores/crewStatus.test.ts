// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { beforeAll, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Pause, resume, restore and archive of ONE crewmate (#685) against the real crew store and `hostCall`. Only the Tauri
// boundary is a fake crew server: it keeps each crewmate's status, answers `crewmate_list` from it and changes it on
// `crewmate_pause` / `crewmate_resume` / `crewmate_archive`, the way hostd does. Two servers: `new` has the
// `crewmate_status` capability, `old` has neither the capability nor the field.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
const status: Record<string, string> = { a: "active", p: "paused", z: "archived" };
const entry = (id: string, withStatus: boolean) => ({
	id,
	name: `Crew ${id}`,
	role: "",
	agent: "omp",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
	...(withStatus ? { status: status[id] } : {}),
});
const NEXT = { crewmate_pause: "paused", crewmate_resume: "active", crewmate_archive: "archived" };

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list")
			return [
				{ host: "new", name: "New" },
				{ host: "old", name: "Old" },
			];
		if (cmd !== "host_call") return undefined;
		calls.push({ cmd: a.cmd, args: a.args });
		const isNew = a.args.host === "ssh:new";
		switch (a.cmd) {
			case "info":
				return { version: "1.5.0", caps: isNew ? ["pty_attach_raw", "crewmate_status"] : ["pty_attach_raw"] };
			case "crewmate_list":
				return { crewmates: Object.keys(status).map((id) => entry(id, isNew)), paused: false };
			case "crewmate_tasks":
				return { tasks: [] };
			case "crewmate_pause":
			case "crewmate_resume":
			case "crewmate_archive":
				status[a.args.id as string] = NEXT[a.cmd];
				return { id: a.args.id, status: NEXT[a.cmd] };
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("./crew.svelte.ts");
const { until } = await import("../../../test/until.ts");

const by = (host: string, id: string) =>
	crew.servers.find((h) => h.key === host).crewmates.find((c) => c.id === id);
const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd);

beforeAll(async () => {
	await crew.init();
	await until(
		() => crew.servers.every((h) => h.statusCap !== undefined),
		"both servers' capabilities are read",
	);
});

describe("the capability gates the status and the actions", () => {
	test("a server with `crewmate_status` shows each crewmate's status and offers the matching actions", () => {
		expect(crew.statusOf("ssh:new", by("ssh:new", "p"))).toBe("paused");
		expect(crew.statusOf("ssh:new", by("ssh:new", "z"))).toBe("archived");
		expect(crew.statusActionsOf("ssh:new", by("ssh:new", "a"))).toEqual(["pause", "archive"]);
		expect(crew.statusActionsOf("ssh:new", by("ssh:new", "p"))).toEqual(["resume", "archive"]);
		expect(crew.statusActionsOf("ssh:new", by("ssh:new", "z"))).toEqual(["restore"]);
	});

	test("an older server has no field and no capability: active, no actions", () => {
		const c = by("ssh:old", "a");
		expect(c.status).toBeUndefined();
		expect(crew.statusOf("ssh:old", c)).toBe("active");
		expect(crew.statusActionsOf("ssh:old", c)).toEqual([]);
	});

	test("a status the build does not know is `unknown` and offers nothing", () => {
		const c = { ...by("ssh:new", "a"), status: "unknown" };
		expect(crew.statusActionsOf("ssh:new", c)).toEqual([]);
	});
});

describe("setStatus", () => {
	test("pause sends crewmate_pause with the crewmate id to its server, then the list shows it paused", async () => {
		calls.length = 0;
		await crew.setStatus("ssh:new", "a", "pause");
		expect(sent("crewmate_pause")).toEqual([{ cmd: "crewmate_pause", args: { host: "ssh:new", id: "a" } }]);
		expect(crew.statusOf("ssh:new", by("ssh:new", "a"))).toBe("paused");
		expect(sent("crewmate_list").some((c) => c.args.host === "ssh:new")).toBe(true);
		expect(crew.statusActionsOf("ssh:new", by("ssh:new", "a"))).toEqual(["resume", "archive"]);
	});

	test("restore and resume are the same command, and archive is its own", async () => {
		calls.length = 0;
		await crew.setStatus("ssh:new", "z", "restore");
		expect(sent("crewmate_resume")).toHaveLength(1);
		expect(crew.statusOf("ssh:new", by("ssh:new", "z"))).toBe("active");
		await crew.setStatus("ssh:new", "p", "archive");
		expect(sent("crewmate_archive")[0].args).toEqual({ host: "ssh:new", id: "p" });
		expect(crew.statusOf("ssh:new", by("ssh:new", "p"))).toBe("archived");
	});

	test("the crewmate of the open chat gets its tasks read again (the pause cancelled the running one)", async () => {
		crew.selected = { hostKey: "ssh:new", crewmateId: "a", hostName: "New" };
		calls.length = 0;
		await crew.setStatus("ssh:new", "a", "resume");
		expect(sent("crewmate_tasks")).toHaveLength(1);
		crew.selected = null;
	});
});
