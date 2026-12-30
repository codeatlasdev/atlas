// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import byProject from "../../../../../testdata/crew/member_list_projects.json" with { type: "json" };

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd?: string }) =>
		a?.cmd === "info" ? { caps: ["crew_people"] } : a?.cmd === "member_list" ? byProject.as_owner : {},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { forgetSharedPeople, loadSharedPeople } = await import("#lib/crew/people/people.svelte.ts");
const { peopleOf } = await import("./people.ts");
afterEach(forgetSharedPeople);

// The server is shared by two projects: the people under one are whoever sees all of it and whoever is there for it.
test("under a project are its people, not everybody of the server", async () => {
	await loadSharedPeople("ssh:box");
	const names = (group: string) =>
		peopleOf(["ssh:box"], [{ hostKey: "ssh:box", id: group }]).map((p) => p.person.name);
	expect(names("group-ac")).toEqual(["Owner", "Rica", "Vera"]);
	expect(names("group-blue")).toEqual(["Owner", "Rica"]);
	// A project nobody else is in is the owner alone, which is no team.
	expect(names("group-other")).toEqual([]);
});
