// @ts-nocheck
import { describe, expect, test } from "bun:test";
import { stepPhrase, workingLabel } from "./stepPhrase.ts";

// A step is what hostd records per tool call: "<tool> <first string argument>" (crates/atlas-host/src/crew/runner.rs).
// The working line shows it as a short phrase, so the user sees what the crewmate is doing, not just "Working".
describe("stepPhrase", () => {
	test("reading a file names the file, not its full path", () => {
		expect(stepPhrase("Read /var/lib/atlas-crew/.atlas/crew/x/work/src/routes/login.svelte")).toBe(
			"Reading login.svelte",
		);
		expect(stepPhrase("read src/app.ts")).toBe("Reading app.ts");
	});

	test("edits and writes", () => {
		expect(stepPhrase("Edit src/lib/api.ts")).toBe("Editing api.ts");
		expect(stepPhrase("write CHANGELOG.md")).toBe("Writing CHANGELOG.md");
	});

	test("shell commands say what kind of command, by its program", () => {
		expect(stepPhrase("Bash git status")).toBe("Checking git");
		expect(stepPhrase("bash bun test src/lib")).toBe("Running the tests");
		expect(stepPhrase("bash cargo test -p atlas-host")).toBe("Running the tests");
		expect(stepPhrase("bash npm install")).toBe("Installing dependencies");
		expect(stepPhrase("bash gh pr create --fill")).toBe("Working on GitHub");
		expect(stepPhrase("bash ls -la")).toBe("Running ls");
	});

	test("searching", () => {
		expect(stepPhrase("Grep handleLogin")).toBe('Searching for "handleLogin"');
		expect(stepPhrase("glob **/*.svelte")).toBe("Looking for files");
	});

	test("web search and fetch say Searching the web", () => {
		expect(stepPhrase("WebSearch how to use Svelte 5 runes")).toBe("Searching the web");
		expect(stepPhrase("websearch query")).toBe("Searching the web");
		expect(stepPhrase("WebFetch https://example.com")).toBe("Searching the web");
		expect(stepPhrase("web_search query")).toBe("Searching the web");
		expect(stepPhrase("web_fetch url")).toBe("Searching the web");
	});

	// Seen on a real crew server: Claude Code's plan tool showed as "Using todowrite" under the checklist it fills.
	test("every engine's plan tool says Updating the plan", () => {
		for (const call of ["TodoWrite", "todowrite", "update_plan", "todo start"]) {
			expect(stepPhrase(call)).toBe("Updating the plan");
		}
	});

	test("Task and dispatch say Delegating", () => {
		expect(stepPhrase("Task run the tests")).toBe("Delegating");
		expect(stepPhrase("task fix the bug")).toBe("Delegating");
		expect(stepPhrase("dispatch worker")).toBe("Delegating");
	});

	test("a tool it does not know still reads as a sentence, never a raw id", () => {
		expect(stepPhrase('mcp__linear__save_issue {"x":1}')).toBe("Using save issue");
		// (`todo` was the example here; it is omp's plan tool, named above.)
		expect(stepPhrase("lsp")).toBe("Using lsp");
	});

	test("nothing yet is the plain working line", () => {
		expect(stepPhrase(undefined)).toBe("Working");
		expect(stepPhrase("")).toBe("Working");
	});
});

// The working line says what is really going on: no clock picks its words.
describe("workingLabel", () => {
	const at = (s: number) => s * 1000;

	test("a fresh step shows what it did", () => {
		expect(workingLabel("Read src/app.ts", at(10), at(11))).toBe("Reading app.ts");
	});

	test("a step that is no longer fresh, and no step at all, are the one honest word, never a rotating made-up one", () => {
		for (const now of [at(16), at(20), at(300)]) {
			expect(workingLabel("Read src/app.ts", at(10), now)).toBe("Thinking");
		}
		expect(workingLabel(undefined, undefined, at(1))).toBe("Thinking");
	});
});

test("an omp hashline edit target names the file, not the [path#TAG] anchor", () => {
	expect(stepPhrase("edit [apps/store/src/lib/analytics/footer-contact.test.ts#07A1]")).toBe(
		"Editing footer-contact.test.ts",
	);
	// hostd keeps 80 characters of a step, which can cut the closing bracket.
	expect(stepPhrase("edit [apps/store/src/lib/analytics/footer-contact.test.ts#07")).toBe(
		"Editing footer-contact.test.ts",
	);
});

// Seen live: the agent runs "cd apps/store && bun test" and the card said "Running cd".
test("a leading cd into a folder does not hide the command it runs", () => {
	expect(stepPhrase("bash cd apps/store && bun test 2>&1 | tail")).toBe("Running the tests");
	expect(stepPhrase("bash cd apps/store && git status")).toBe("Checking git");
	expect(stepPhrase("bash cd /tmp; ls -la")).toBe("Running ls");
	expect(stepPhrase("bash cd apps/store")).toBe("Running cd");
});
