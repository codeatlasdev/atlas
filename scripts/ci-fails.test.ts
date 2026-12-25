// `bun run ci:fails` against a fake gh that serves a run, its jobs and their raw logs the way GitHub does: timestamps,
// terminal colours, the refusal to print escape sequences without --allow-escape-sequences.
import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const dir = mkdtempSync(join(tmpdir(), "ci-fails-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

const stamp = (lines: string[]) => lines.map((l) => `2026-12-23T02:41:17.1234567Z ${l}`).join("\r\n");
const C = "\x1b[31;1m";
const O = "\x1b[0m";

const NEXTEST = stamp([
	`${C}        FAIL${O} [   0.215s] (  12/7253) ${C}atlas-host${O} crew::tests::budget::an_over_budget_start`,
	"  thread 'crew::tests::budget::an_over_budget_start' panicked at crates/atlas-host/src/crew/tests/budget.rs:41:9:",
	"  assertion `left == right` failed",
	"     TIMEOUT [ 180.000s] atlas-cli::mcp running::hangs",
	`${C}error[E0432]${O}: unresolved import \`super::spawn\``,
	"   --> crates/atlas-host/src/x.rs:3:5",
]);
const BUN = stamp([
	"##[group]scripts\\batch.test.ts:",
	"(fail) bun run batch > merges what it can [4389.50ms]",
	"##[endgroup]",
	"##[group]src/lib/crew/card.test.ts:",
	"# Unhandled error between tests",
	"error: Cannot find module 'x'",
	"##[endgroup]",
	"1 tests failed:",
	"(fail) bun run batch > merges what it can [4389.50ms]",
	"bundle budget: jsGzip is 900,001 bytes, over 900,000",
]);

interface World {
	jobs: { id: number; name: string; conclusion: string | null; steps: number }[];
	logs: Record<number, string>;
	status?: string;
}

function ci(world: World, ...args: string[]) {
	const gh = join(dir, `gh-${Bun.randomUUIDv7()}.ts`);
	writeFileSync(
		gh,
		`const w = ${JSON.stringify(world)};
const args = process.argv.slice(2);
const path = args.find((a) => a.startsWith("repos/")) ?? "";
const run = { id: 77, attempt: 1, sha: "a".repeat(40), status: w.status ?? "completed", conclusion: w.status ? null : "failure", url: "https://x/77", title: "CI" };
if (args[0] === "repo") console.log("o/r");
else if (path.includes("/logs")) {
	const log = w.logs[Number(path.split("/").at(-2))];
	if (log === undefined) { console.error("gh: Not Found (HTTP 404)"); process.exit(1); }
	if (!args.includes("--allow-escape-sequences") && log.includes("\\x1b")) console.error("the response contains terminal escape sequences; pass --allow-escape-sequences to output it anyway");
	else process.stdout.write(log);
} else if (path.includes("/jobs")) console.log(w.jobs.map((j) => JSON.stringify(j)).join("\\n"));
else if (path.includes("/runs")) console.log(JSON.stringify(run));
else process.exit(9);
`,
	);
	const r = Bun.spawnSync([process.execPath, join(import.meta.dir, "ci-fails.ts"), ...args], { env: { ...process.env, GH: gh }, stdout: "pipe", stderr: "pipe" });
	return { code: r.exitCode, out: r.stdout.toString(), err: r.stderr.toString() };
}

const job = (id: number, name: string, conclusion: string | null = "failure") => ({ id, name, conclusion, steps: 5 });

describe("bun run ci:fails", () => {
	const world: World = {
		status: "in_progress",
		jobs: [job(1, "Rust (Linux 1/2)"), job(2, "Rust (Windows)"), job(3, "Repo scripts"), job(4, "Mobile app", null), job(5, "Site build", "success"), job(9, "CI")],
		logs: { 1: NEXTEST, 2: NEXTEST, 3: BUN },
	};

	test("names each failure once with its jobs, what is still pending, and the commands that rerun just the tests", () => {
		const r = ci(world, "77", "--json");
		expect(r.code, r.err).toBe(1);
		const j = JSON.parse(r.out);
		expect(j.run).toMatchObject({ id: 77, sha: "a".repeat(40), status: "in_progress" });
		expect(j.pending).toEqual(["Mobile app"]);
		const got = j.failures.map((f: { kind: string; name: string; file?: string; jobs: string[] }) => [f.kind, f.name, f.file, f.jobs.length]);
		expect(got).toEqual([
			["nextest", "crew::tests::budget::an_over_budget_start", "atlas-host", 2],
			["panic", "crates/atlas-host/src/crew/tests/budget.rs:41:9: assertion `left == right` failed", undefined, 2],
			["nextest", "running::hangs", "atlas-cli::mcp", 2],
			["compile", "error[E0432]: unresolved import `super::spawn` --> crates/atlas-host/src/x.rs:3:5", undefined, 2],
			["bun", "bun run batch > merges what it can", "scripts/batch.test.ts", 1],
			["bun", "(the whole file failed)", "src/lib/crew/card.test.ts", 1],
			["bundle", "bundle budget: jsGzip is 900,001 bytes, over 900,000", undefined, 1],
		]);
		expect(j.rerun).toEqual([
			"atlas run --heavy -- cargo nextest run -p atlas-host -p atlas-cli -E 'test(=crew::tests::budget::an_over_budget_start) + test(=running::hangs)'",
			"bun test ./scripts/batch.test.ts",
			"cd apps/desktop && bun run test src/lib/crew/card.test.ts",
		]);
	});

	test("the human report says the same", () => {
		const r = ci(world, "--branch", "perf/x");
		expect(r.out).toContain("in_progress");
		expect(r.out).toContain("still pending: Mobile app");
		expect(r.out).toContain("crew::tests::budget::an_over_budget_start");
		expect(r.out).toContain("bun test ./scripts/batch.test.ts");
	});

	test("a failed job whose log cannot be read or is empty is an error, never a clean report", () => {
		for (const logs of [{}, { 1: "" }] as World["logs"][]) {
			const r = ci({ jobs: [job(1, "Rust (macOS)")], logs }, "77");
			expect(r.code).toBe(2);
			expect(r.out).toContain("Rust (macOS): could not read its log");
		}
	});

	test("a failed job with nothing recognised shows its error lines", () => {
		const r = ci({ jobs: [job(1, "Workflow lint")], logs: { 1: stamp(["zizmor found things", "##[error]Process completed with exit code 14."]) } }, "77");
		expect(r.code).toBe(1);
		expect(r.out).toContain("Process completed with exit code 14.");
	});

	test("no failed job: exit 0", () => {
		expect(ci({ jobs: [job(5, "Site build", "success")], logs: {} }, "77").code).toBe(0);
	});
});

describe("the frontend job", () => {
	const { parseLog, reruns, endOf } = require("./ci-fails.ts") as typeof import("./ci-fails.ts");

	test("names the type errors of svelte-check with their place, not its warnings", () => {
		const log = stamp([
			"/home/runner/work/atlas/atlas/apps/desktop/src/lib/a.svelte:3:1",
			`${C}Warn${O}: unused CSS selector (css)`,
			"/home/runner/work/atlas/atlas/apps/desktop/src/lib/crew/TaskNotes.svelte:35:50",
			`${C}Error${O}: Argument of type 'SectionId' is not assignable to parameter of type 'ProfileFocus'.`,
			"Error: a line no place comes before",
			"svelte-check found 1 errors and 1 warnings in 2 files",
		]);
		expect(parseLog(log)).toEqual([
			{ kind: "types", file: "apps/desktop/src/lib/crew/TaskNotes.svelte", name: "35:50 Argument of type 'SectionId' is not assignable to parameter of type 'ProfileFocus'." },
		]);
		expect(reruns(parseLog(log))).toEqual(["cd apps/desktop && bunx svelte-check --tsconfig ./tsconfig.json --threshold error"]);
	});

	test("names the files `bun fmt --check` lists and the command that changes them", () => {
		const dir = mkdtempSync(join(tmpdir(), "ci-fails-"));
		try {
			mkdirSync(join(dir, "src"));
			for (const f of ["a.ts", "b.ts"]) writeFileSync(join(dir, "src", f), "export const a = {b:1}\n");
			writeFileSync(join(dir, "src/broken.ts"), "let = =\n");
			const r = Bun.spawnSync(["bun", "fmt", "--no-script", "--check", "src"], { cwd: dir, stdout: "pipe", stderr: "pipe" });
			const log = stamp(["src/not-this-one.ts", "$ bun fmt --check src", ...`${r.stdout}${r.stderr}`.split("\n")]);
			expect(parseLog(log)).toEqual([
				{ kind: "format", name: "src/a.ts" },
				{ kind: "format", name: "src/b.ts" },
			]);
			expect(reruns(parseLog(log))).toEqual(["cd apps/desktop && bun fmt src/a.ts src/b.ts"]);
		} finally {
			rmSync(dir, { recursive: true, force: true });
		}
	});

	test("the end of an unrecognised log is the end of the step, not of the job's cleanup", () => {
		expect(endOf(stamp(["the cause", "##[error]Process completed with exit code 1.", "Post job cleanup.", "[command]/usr/bin/git version"]))).toEqual([
			"the cause",
			"##[error]Process completed with exit code 1.",
		]);
	});
});
