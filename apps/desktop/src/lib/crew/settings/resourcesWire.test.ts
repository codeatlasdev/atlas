// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";
import {
	bpsToMb,
	loadCrewmateResources,
	loadServerResources,
	pctToCores,
	saveCrewmateLimits,
	saveServerResources,
} from "./resources.ts";

// CPU, disk and heavy-job limits (#710) against the payloads the real serializer wrote
// (`crew_resources.json`, crates/atlas-host/src/crew/tests/resource_limits.rs); only the Tauri boundary is stubbed.
const path = join(import.meta.dir, "../../../../../mobile/test/fixtures/crew_resources.json");
const wire = existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : null;

let caps: string[] = [];
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd === "info") return { caps };
		if (a.cmd === "crew_resources_get") return wire.crew_resources_get;
		if (a.cmd === "crewmate_resources") return wire.crewmate_resources;
		return {};
	},
}));

beforeEach(() => {
	calls.length = 0;
	caps = ["crew_limits", "crew_resources"];
});

describe("limits of a crew server, as hostd serializes them", () => {
	test("a server without crew_resources is not asked for its limits", async () => {
		caps = ["crew_limits"];
		expect(await loadServerResources("ssh:me@box")).toBeNull();
		expect(calls.map((c) => c.cmd)).toEqual(["info"]);
	});

	test("the server's defaults and what the machine can apply are what the types say", async () => {
		const s = await loadServerResources("ssh:me@box");
		expect(s.defaults.agent_cpu_max_pct).toBe(800);
		expect(s.defaults.agent_heavy_hold_minutes).toBe(30);
		expect(s.applies.cpu.available).toBe(false);
		expect(typeof s.applies.cpu.reason).toBe("string");
		expect(s.applies.heavy.available).toBe(true);
		expect(s.heavy_hold_minutes.source).toBe("built_in");
	});

	test("a crewmate's limit says where it came from, and its own is the one the boxes hold", async () => {
		const r = await loadCrewmateResources("ssh:me@box", "abc");
		expect(r.limits.cpu_max_pct).toEqual({ value: 200, source: "crewmate" });
		expect(pctToCores(r.limits.cpu_max_pct.value)).toBe("2");
		expect(bpsToMb(r.limits.io_read_bps_max.value)).toBe("8");
		// The server's hold applies where the crewmate said nothing.
		expect(r.limits.heavy_hold_minutes).toEqual({ value: 30, source: "server" });
	});

	test("a save sends the keys of its scope, and an absent field is left out", async () => {
		await saveCrewmateLimits("ssh:me@box", "abc", { cpu_max_pct: 150, heavy_hold_minutes: -1 });
		await saveServerResources("ssh:me@box", { io_write_bps_max: 0 });
		const [own, server] = calls.filter((c) => c.cmd !== "crew_resources_get");
		expect(own.cmd).toBe("crewmate_limits_set");
		expect(own.args).toEqual({ host: "ssh:me@box", id: "abc", cpu_max_pct: 150, heavy_hold_minutes: -1 });
		expect(server.cmd).toBe("crew_resources_set");
		expect(server.args.agent_io_write_bps_max).toBe(0);
		expect(server.args.agent_cpu_max_pct).toBeUndefined();
	});
});
