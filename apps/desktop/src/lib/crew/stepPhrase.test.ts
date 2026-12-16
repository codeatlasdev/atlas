// @ts-nocheck
import { describe, expect, test } from "bun:test";
import { stepGroups, stepPhrase, workingLabel, workingLine } from "./stepPhrase.ts";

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

describe("workingLine", () => {
	const run = (extra = {}) => ({ seq: 9, gen: 0, rows: [], approvals: [], ...extra });
	const row = (extra = {}) => ({
		seq: 2,
		callId: "c1",
		tool: "Bash",
		summary: "cargo test -p atlas-host",
		status: "running",
		startedAt: 5000,
		...extra,
	});
	const now = 20_000;

	test("a call held for the person's OK comes first, even over a running tool and a question", () => {
		const held = { req: "r", tool: "Bash", seq: 3, heldAt: 7000, expiresAt: 0 };
		const line = workingLine({ run: run({ rows: [row()], approvals: [held] }), asking: true, now });
		expect(line).toEqual({ label: "Waiting for your OK to run Bash", waiting: true, since: 7000 });
		// The prompt reaches the view before the run event says anything: the tool is the one it names.
		expect(workingLine({ heldTool: "mcp__atlas__capture", asking: false, now }).label).toBe(
			"Waiting for your OK to run capture",
		);
		expect(workingLine({ run: run({ phase: "waiting", waitingOn: "call" }), asking: false, now }).label).toBe(
			"Waiting for your OK to run a call",
		);
	});

	test("then a question it asked, then delegated work: both are waiting, not working", () => {
		expect(workingLine({ asking: true, now })).toEqual({ label: "Has a question for you", waiting: true });
		expect(
			workingLine({ run: run({ phase: "waiting", waitingOn: "question" }), asking: false, now }).label,
		).toBe("Has a question for you");
		expect(workingLine({ run: run({ phase: "waiting", waitingOn: "child" }), asking: false, now })).toEqual({
			label: "Waiting for delegated work",
			waiting: true,
		});
	});

	test("then the tool it is in the middle of, in plain words, with when it began", () => {
		const line = workingLine({ run: run({ rows: [row()] }), asking: false, now });
		expect(line).toEqual({ label: "Running the tests", since: 5000, waiting: false });
	});

	test("a server without run events keeps showing the latest recorded step while it is fresh, else one word", () => {
		expect(workingLine({ asking: false, step: "Read src/a.ts", stepAt: now - 1000, now }).label).toBe(
			"Reading a.ts",
		);
		expect(workingLine({ asking: false, step: "Read src/a.ts", stepAt: now - 9000, now }).label).toBe(
			"Thinking",
		);
	});

	// Run events are the signal: no clock picks the word, so a fresh legacy step does not change what they say.
	test("with run events the phase is what they say: starting the engine, then thinking between calls", () => {
		const starting = workingLine({
			run: run(),
			asking: false,
			engine: "omp",
			step: "Read a.ts",
			stepAt: now,
			now,
		});
		expect(starting).toEqual({ label: "Starting omp", waiting: false });
		// The same run, 10 minutes later, still says the same: nothing was heard, and no timer rewrites that.
		expect(workingLine({ run: run(), asking: false, engine: "omp", now: now + 600_000 }).label).toBe(
			"Starting omp",
		);
		const between = run({ rows: [row({ status: "ok" })] });
		expect(workingLine({ run: between, asking: false, engine: "omp", now }).label).toBe("Thinking");
		// Something of the reply is heard: it is past starting.
		expect(workingLine({ run: run({ text: "done" }), asking: false, engine: "omp", now }).label).toBe(
			"Thinking",
		);
	});

	test("the engine's silence is said with its minutes, but never while a tool is running", () => {
		const quiet = workingLine({ run: run({ stalledSecs: 125 }), asking: false, engine: "omp", now });
		expect(quiet).toEqual({ label: "No answer from omp for 2 min", waiting: false, stalledSecs: 125 });
		// hostd says it once: ten minutes later the line counts the ten minutes, not the two it was told.
		const told = run({ stalledSecs: 125, stalledSince: now - 125_000 });
		expect(workingLine({ run: told, asking: false, engine: "omp", now: now + 600_000 }).label).toBe(
			"No answer from omp for 12 min",
		);
		// Under a minute still reads "1 min", never "0 min".
		expect(workingLine({ run: run({ stalledSecs: 40 }), asking: false, engine: "omp", now }).label).toBe(
			"No answer from omp for 1 min",
		);
		// A long `cargo test` is not a silent engine.
		const tool = workingLine({
			run: run({ rows: [row()], stalledSecs: 300 }),
			asking: false,
			engine: "omp",
			now,
		});
		expect(tool.stalledSecs).toBeUndefined();
		expect(tool.label).toBe("Running the tests");
		// A held call outranks it: the person is the one being waited for.
		const held = { req: "r", tool: "Bash", seq: 3, heldAt: 7000, expiresAt: 0 };
		expect(
			workingLine({ run: run({ approvals: [held], stalledSecs: 300 }), asking: false, engine: "omp", now })
				.waiting,
		).toBe(true);
	});

	test("a provider refusal counts down to the next attempt, then says it is trying, and a plan limit says when it resets", () => {
		const retry = { why: "rate_limit", attempt: 2, max: 10, delayMs: 40_000, at: now - 5_000 };
		const engine = "Claude Code";
		expect(workingLine({ run: run({ retry }), asking: false, engine, now })).toEqual({
			label: "Claude Code's provider is busy, trying again in 35 s (attempt 2 of 10)",
			waiting: true,
		});
		expect(workingLine({ run: run({ retry }), asking: false, engine, now: now + 60_000 }).label).toBe(
			"Claude Code's provider is busy, trying again (attempt 2 of 10)",
		);
		// It outranks the silence it causes: the engine is waiting on the provider, not stuck.
		expect(
			workingLine({ run: run({ retry, stalledSecs: 130 }), asking: false, engine, now }).stalledSecs,
		).toBeUndefined();
		const limit = { ...retry, why: "usage_limit", resetsAt: Date.UTC(2026, 11, 16, 14, 0) };
		expect(workingLine({ run: run({ retry: limit }), asking: false, engine, now }).label).toBe(
			"Claude Code's plan limit is used up, it resets at 2:00 PM",
		);
	});
});

// The live card grouped steps only by the latest title: when omp moved to its next piece of work the earlier steps
// vanished, and once the task ended only a tiny "activity" toggle was left. Each title is now a section of the chat.
describe("stepGroups", () => {
	const s = (text, group, ts = 0) => ({ ts, text, group });

	test("consecutive steps under one title form one group; a new title opens the next", () => {
		const g = stepGroups(
			[s("read a.ts", "CART: Testar"), s("bash bun test", "CART: Testar"), s("edit b.ts", "FIX: Corrigir")],
			true,
		);
		expect(g.map((x) => [x.title, x.steps.length, x.done])).toEqual([
			["CART: Testar", 2, true],
			["FIX: Corrigir", 1, false],
		]);
	});

	test("steps before omp's first real title join that first group instead of an untitled one", () => {
		const g = stepGroups([s("read memory.md"), s("bash git status"), s("read a.ts", "CART: Testar")], true);
		expect(g.map((x) => [x.title, x.steps.length])).toEqual([["CART: Testar", 3]]);
	});

	test("when the task is over every group is done; with no title at all there is one untitled group", () => {
		expect(stepGroups([s("read a.ts", "A"), s("read b.ts", "B")], false).every((x) => x.done)).toBe(true);
		expect(stepGroups([s("read a.ts")], true).map((x) => [x.title, x.done])).toEqual([[undefined, false]]);
		expect(stepGroups([], true)).toEqual([]);
	});

	// Seen live: omp's title reached the task only after its 12 steps, so none carried a group.
	test("steps that never got a title take the task's own title", () => {
		const g = stepGroups([s("read a.ts"), s("read b.ts")], false, "STORE: Explicar");
		expect(g.map((x) => [x.title, x.steps.length])).toEqual([["STORE: Explicar", 2]]);
		expect(stepGroups([s("read a", "A")], false, "T").map((x) => x.title)).toEqual(["A"]);
	});

	test("a title that comes back later is a new group, so the order of the work is kept", () => {
		const g = stepGroups([s("read a", "A"), s("read b", "B"), s("read c", "A")], false);
		expect(g.map((x) => x.title)).toEqual(["A", "B", "A"]);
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
