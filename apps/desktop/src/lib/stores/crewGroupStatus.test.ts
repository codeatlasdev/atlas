// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { beforeAll, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import fixture from "../../../../../testdata/crew/crew_groups.json" with { type: "json" };

// Pausing and resuming a whole group (#685) against the real crew store and `hostCall`. Only the Tauri boundary is a
// fake crew server: it keeps one group's status, answers `group_list` from it (the entry is the real one hostd's
// serializer wrote) and changes it on `group_pause` / `group_resume`. `new` has `group_status`, `old` has `crew_groups`
// only.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let status = "active";
const group = () => ({ ...fixture.group_list.groups[0], status });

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
				return { version: "1.5.0", caps: isNew ? ["crew_groups", "group_status"] : ["crew_groups"] };
			case "crewmate_list":
				return { crewmates: [], paused: false };
			case "crewmate_tasks":
				return { tasks: [] };
			case "group_list":
				return { groups: [group()] };
			case "group_pause":
			case "group_resume":
				status = a.cmd === "group_pause" ? "paused" : "active";
				return group();
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("./crew.svelte.ts");
const { until } = await import("../../../test/until.ts");

const id = fixture.group_list.groups[0].id;
const statusOn = (host: string) => crew.servers.find((h) => h.key === host).groups[0].status;

beforeAll(async () => {
	await crew.init();
	await until(() => crew.servers.every((h) => h.groups?.length), "both servers' groups are read");
});

describe("group pause and resume", () => {
	test("only a server with `group_status` offers an action", () => {
		expect(crew.groupActionsOf("ssh:new", id)).toEqual(["pause"]);
		expect(crew.groupActionsOf("ssh:old", id)).toEqual([]);
	});

	test("pause sends group_pause with the group id to its server, then the list shows it paused", async () => {
		calls.length = 0;
		await crew.setGroupStatus("ssh:new", id, "pause");
		expect(calls.filter((c) => c.cmd === "group_pause")).toEqual([
			{ cmd: "group_pause", args: { host: "ssh:new", id } },
		]);
		await until(() => statusOn("ssh:new") === "paused", "the list shows the group paused");
		expect(crew.groupActionsOf("ssh:new", id)).toEqual(["resume"]);
	});

	test("resume is its own command and the group is active again", async () => {
		calls.length = 0;
		await crew.setGroupStatus("ssh:new", id, "resume");
		expect(calls.filter((c) => c.cmd === "group_resume")).toHaveLength(1);
		await until(() => statusOn("ssh:new") === "active", "the list shows the group active");
	});
});
