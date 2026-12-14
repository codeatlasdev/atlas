// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { plainText } from "./plainText.ts";

test("a reply's markdown reads as one plain line in a one-line preview", () => {
	const reply =
		"## Done\n\n- fixed **the build** in `ci.yml`\n- see [the run](https://x/1)\n> all green\n```sh\nbun test\n```";
	expect(plainText(reply)).toBe("Done fixed the build in ci.yml see the run all green bun test");
});

test("text that only looks like markers mid-line is kept", () => {
	expect(plainText("3 - 1 = 2 and 2 * 3 = 6 #1")).toBe("3 - 1 = 2 and 2 * 3 = 6 #1");
});
