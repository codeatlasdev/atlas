// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { parseFollows, toggled } from "./follows.svelte.ts";

describe("follows", () => {
	test("the owner follows nothing: their menu offers no Follow", () => {
		expect(parseFollows({ owner: true, follows: [] })).toBeNull();
		expect(parseFollows(null)).toBeNull();
	});
	test("a member's list is read as hostd keeps it", () => {
		expect(parseFollows({ owner: false, follows: ["crewmate:c1", 3] })).toEqual(["crewmate:c1"]);
		expect(parseFollows({ owner: false })).toEqual([]);
	});
	test("following twice is stopping", () => {
		expect(toggled([], "task:t1")).toEqual(["task:t1"]);
		expect(toggled(["task:t1", "crewmate:c1"], "task:t1")).toEqual(["crewmate:c1"]);
	});
});
