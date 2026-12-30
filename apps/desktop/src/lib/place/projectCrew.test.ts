// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { crewOfProject, repoKey } from "./projectCrew.ts";

test("one repository has one key however it is written", () => {
	for (const url of [
		"git@github.com:Acme/Shop.git",
		"https://github.com/acme/shop",
		"ssh://git@github.com:22/acme/shop.git",
		"https://token@github.com/acme/shop.git/",
	])
		expect(repoKey(url)).toBe("github.com/acme/shop");
	expect(repoKey("")).toBeNull();
});

test("a project's crew is who works on its repository, or on its folder of this computer", () => {
	const shop = { kind: "git", url: "git@github.com:acme/shop.git" };
	const servers = [
		{ key: "", crewmates: [{ id: "here", project: { kind: "path", path: "/p/shop" } }] },
		{
			key: "ssh:box",
			groups: [{ id: "g", projects: ["github.com/acme/shop"] }],
			crewmates: [
				{ id: "a", project: shop },
				{ id: "other", project: { kind: "git", url: "https://github.com/acme/blog" } },
				// A path on a server is not this computer's folder of the same name.
				{ id: "path", project: { kind: "path", path: "/p/shop" } },
				{ id: "grouped", group: "g" },
			],
		},
	];
	const found = crewOfProject({ root: "/p/shop", key: "github.com/acme/shop" }, servers);
	expect(found.crewmates.map((c) => c.id)).toEqual(["here", "a", "grouped"]);
	expect(found.groups.map((g) => g.id)).toEqual(["g"]);
	// Without a remote only the folder can tell.
	expect(crewOfProject({ root: "/p/shop", key: null }, servers).crewmates.map((c) => c.id)).toEqual(["here"]);
});
