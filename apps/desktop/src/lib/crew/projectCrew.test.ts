// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import type { Crewmate } from "#lib/crew.ts";
import { parseGroups } from "./groups.ts";
import { crewByKey, crewOfProject } from "./projectCrew.ts";

const mate = (id: string, project_key?: string) => ({ id, project_key }) as Crewmate;

describe("who works on a project", () => {
	const servers = [
		{
			key: "",
			crewmates: [mate("a", "github.com/o/app"), mate("folder")],
			groups: parseGroups({
				groups: [
					{ id: "g1", name: "Web", projects: [], project_keys: ["github.com/o/app", "github.com/up/app"] },
					// An older crew server: URLs, no keys. Nothing is guessed from them.
					{ id: "old", name: "Old", projects: ["https://github.com/o/app"] },
				],
			}),
		},
		{ key: "ssh:box", crewmates: [mate("a", "github.com/up/app"), mate("other", "github.com/o/other")] },
	];
	const byKey = crewByKey(servers);

	test("a project gets the crewmates and groups of every server on any of its repositories, each once", () => {
		expect(crewOfProject({ keys: ["github.com/o/app", "github.com/up/app"] }, byKey)).toEqual({
			crewmates: [
				{ hostKey: "", id: "a" },
				{ hostKey: "ssh:box", id: "a" },
			],
			groups: [{ hostKey: "", id: "g1" }],
		});
	});

	test("a project with no repository, or one nobody is on, has no crew", () => {
		const nobody = { crewmates: [], groups: [] };
		expect(crewOfProject({ keys: [] }, byKey)).toEqual(nobody);
		expect(crewOfProject({}, byKey)).toEqual(nobody);
		expect(crewOfProject({ keys: ["gitlab.com/o/app"] }, byKey)).toEqual(nobody);
	});
});
