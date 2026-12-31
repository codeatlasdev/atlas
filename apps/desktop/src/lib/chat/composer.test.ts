// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { pushHistory } from "./composer.ts";

test("pushHistory moves a repeated prompt to the front and caps the list", () => {
	expect(pushHistory(["a", "b", "c"], "b")).toEqual(["b", "a", "c"]);
	const long = Array.from({ length: 60 }, (_, i) => `m${i}`);
	expect(pushHistory(long, "new").length).toBe(50);
});
