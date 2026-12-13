// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// `crew.init()` lists the servers again, so what the store learned about a server of the same key (here: it keeps no
// groups) must not outlive it: the second list below is the same key on a server that was upgraded in between.
let caps: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string }) => {
		if (cmd === "crew_servers_list") return [{ host: "box", name: "Box" }];
		if (cmd !== "host_call") return undefined;
		switch (a.cmd) {
			case "info":
				return { version: "1.5.0", caps };
			case "crewmate_list":
				return { crewmates: [], paused: false };
			case "crewmate_tasks":
				return { tasks: [] };
			case "group_list":
				return { groups: [{ id: "g1", name: "Core", members: [], status: "active" }] };
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { crew } = await import("./crew.svelte.ts");
const { until } = await import("../../../test/until.ts");

const groupsOf = () => crew.servers.find((h) => h.key === "ssh:box").groups;

test("a server listed again with groups is read for them, whatever the previous listing of its key said", async () => {
	await crew.init();
	await until(() => crew.servers.find((h) => h.key === "ssh:box").crewmates, "the first listing is read");
	expect(groupsOf()?.length ?? 0).toBe(0);
	caps = ["crew_groups"];
	await crew.init();
	await until(() => groupsOf()?.length, "the groups of the upgraded server are read");
	expect(groupsOf().map((g) => g.id)).toEqual(["g1"]);
	crew.dispose();
});
