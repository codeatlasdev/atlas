// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import fixture from "../../../../../testdata/crew/crew_github_status.json" with { type: "json" };

// `githubCrew` against the three answers a real hostd wrote for `crew_github_status` (`crew_github_status.json`): only the
// Tauri boundary is scripted. What the store keeps, and what it says about the server, is the real store's.
let answer: unknown;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => {
		if (cmd === "host_call") return answer;
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
const { githubCrew } = await import("./githubCrew.svelte.ts");

describe("crew_github_status fixture", () => {
	// The store is one per process: every server it heard of reads as logged out again.
	beforeEach(async () => {
		answer = fixture.logged_out;
		for (const host of githubCrew.statuses.keys()) await githubCrew.loadServer(host);
	});

	test.each(Object.keys(fixture))("%s is read as written", async (name) => {
		answer = fixture[name];
		await githubCrew.loadServer(name);
		expect(githubCrew.statuses.get(name)).toEqual(fixture[name]);
	});

	test("only a login makes the integration connected", async () => {
		answer = fixture.not_installed;
		await githubCrew.loadServer("a");
		answer = fixture.logged_out;
		await githubCrew.loadServer("b");
		expect(githubCrew.connected).toBe(false);
		answer = fixture.logged_in;
		await githubCrew.loadServer("c");
		expect(githubCrew.connected).toBe(true);
	});
});
