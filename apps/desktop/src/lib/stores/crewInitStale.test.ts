// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";

// `crew.init()` makes every entry again, this computer's too. A store that already held a crewmate of the same id on
// this computer's entry (an earlier list, or another suite) took a push for that crewmate as this computer's, found no
// cursor on it and never asked the server that owns the crewmate what changed (#1190). Only the Tauri boundary is fake;
// the answers are the fixtures hostd's serializer wrote (as crewSync.test.ts).
const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../testdata/crew", name), "utf8"));
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
const row = {
	id: "crewmate-1",
	name: "Pat",
	role: "",
	agent: "claude",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
	last: { text: "old", state: "running", ts: 1 },
};

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list") return [{ host: "new", name: "New" }];
		if (cmd !== "host_call") return undefined;
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.args.host !== "ssh:new") return {};
		switch (a.cmd) {
			case "info":
				return { version: "1.5.0", caps: ["crew_run_events", "crew_stream", "crew_sync"] };
			case "crew_sync":
				return a.args.since === undefined
					? fixture("crew_sync_snapshot.json")
					: fixture("crew_sync_delta.json");
			case "crewmate_list":
				return { crewmates: [row], paused: false };
			case "crewmate_tasks":
				return { tasks: [] };
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("./crew.svelte.ts");
const { until } = await import("../../../test/until.ts");

test("a push for a crewmate of the server is asked of that server, whatever this computer's entry held before init", async () => {
	// The store as an earlier list left it: this computer's entry holds a crewmate of the same id.
	crew.servers = [{ key: "", name: "This computer", crewmates: [{ ...row }], ok: true }];
	await crew.init();
	const server = () => crew.servers.find((h) => h.key === "ssh:new");
	await until(() => server().syncCursor !== undefined, "the first cursor is taken");
	await until(() => server().crewmates.length === 1, "the list is read after the cursor");
	calls.length = 0;
	const e = fixture("crewmate_task_slim_event.json");
	await crew["onHostEvent"]({ ...e, task: { ...e.task, state: "done" } });
	await until(() => calls.some((c) => c.cmd === "crew_sync"), "crew_sync is asked");
	expect(calls.find((c) => c.cmd === "crew_sync").args.host).toBe("ssh:new");
	crew.dispose();
});

// Seen in pt-BR on 2026-12-25: Organization said "Sem grupo em This computer".
test("this computer's entry is named in the app's language", async () => {
	const { inLocale } = await import("../../../test/locale.ts");
	await inLocale("pt-BR", () => crew.init());
	expect(crew.servers.find((h) => h.key === "").name).toBe("Este computador");
	crew.dispose();
});
