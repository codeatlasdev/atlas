// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { problemLine } from "./configProblem.ts";

const yaml =
	"services:\n  web:\n    command: bun dev\nactions:\n  - key: m\n    run: x\n  - key: s\n    run: y\n";

test("a validator path points at its own line, list items by their index", () => {
	expect(problemLine(yaml, { path: "actions[1].key", message: "" })).toBe(7);
	expect(problemLine(yaml, { path: "services.web.command", message: "" })).toBe(3);
});

test("a key that is missing points at the closest thing that is written", () => {
	expect(problemLine(yaml, { path: "services.web.port", message: "" })).toBe(3);
});

test("a syntax error has no path: the line its message names", () => {
	expect(problemLine(yaml, { path: "", message: "mapping values are not allowed at line 4 column 2" })).toBe(
		4,
	);
	expect(problemLine(yaml, { path: "", message: "could not read the file" })).toBeNull();
});
