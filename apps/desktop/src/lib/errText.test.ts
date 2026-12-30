// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../test/setup.ts";
import { expect, test } from "bun:test";
import { errText } from "./api.ts";

// Every toast and error card of the app goes through it: a coded rejection nobody worded used to reach the person as JSON.
test("a rejection is said in words, whatever its shape", () => {
	expect(errText("no such folder")).toBe("no such folder");
	expect(errText(new Error("gone"))).toBe("gone");
	expect(errText({ code: "computer.needs_person", args: {}, message: "only a person may" })).toBe(
		"only a person may",
	);
	expect(errText(null)).toBe("null");
});
