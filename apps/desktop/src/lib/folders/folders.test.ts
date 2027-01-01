// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { crewItem, parseFolders } from "./folders.svelte.ts";

test("a folder hostd wrote is read as it is, and one said twice is listed once", () => {
	const one = { id: "a", name: "Release", project: "/p", collapsed: true, items: ["chat:c1"], color: "blue" };
	expect(parseFolders({ folders: [one, one, { name: "no id" }] })).toEqual([
		{ id: "a", name: "Release", collapsed: true, items: ["chat:c1"], color: "blue" },
	]);
	expect(parseFolders(null)).toEqual([]);
});

test("a crewmate of this computer is named the same whether its server key is empty or not", () => {
	expect(crewItem("", "rui")).toBe("crewmate:local/rui");
	expect(crewItem("box", "rui")).toBe("crewmate:box/rui");
});
