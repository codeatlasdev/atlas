// Tests for the CI gate scripts: they decide whether a push to main skips its tests and whether a pull
// request title is accepted, so a wrong answer either ships untested code or blocks every PR.
import { describe, expect, test } from "bun:test";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = join(import.meta.dir, "..");

function run([script, ...args]: string[], env: Record<string, string> = {}) {
	const p = Bun.spawnSync([process.execPath, script!, ...args], { cwd: root, env: { ...process.env, ...env } });
	return { code: p.exitCode, out: p.stdout.toString().trim(), err: p.stderr.toString() };
}

describe("check-pr-title.ts", () => {
	const title = (t: string) => run(["scripts/check-pr-title.ts", t]).code;

	test.each([
		"feat: add the deploy engine",
		"fix(desktop): keep the sidebar width",
		"perf(tui): skip redraws",
		"ci(release.yml): pin actions",
		"feat!: drop the v1 config",
		"refactor(atlas-core)!: rename Channel",
		'Revert "feat: add the deploy engine"',
	])("accepts %p", (t) => expect(title(t)).toBe(0));

	test.each([
		"Add the deploy engine", // no type
		"feat:add", // no space after the colon
		"feat: ", // empty summary
		"Feat: add", // types are lowercase
		"feature: add", // unknown type
		"fix(Desktop): x", // scopes are lowercase
		"fix(): x", // empty scope
		"Merge pull request #3 from x/y", // a merge title
	])("rejects %p", (t) => expect(title(t)).toBe(1));
});

describe("ci-tested.ts", () => {
	// A fake `gh api` answering from a table keyed by the URL path; anything else fails like an API error.
	function fakeGh(answers: Record<string, string>) {
		const dir = mkdtempSync(join(tmpdir(), "ci-tested-"));
		const gh = join(dir, "gh.ts");
		writeFileSync(gh, `const out = (${JSON.stringify(answers)} as Record<string, string>)[process.argv[3]!];\nif (out === undefined) process.exit(1);\nconsole.log(out);\n`);
		return gh;
	}
	const R = "o/r";
	const base = {
		[`repos/${R}/git/commits/squash`]: "TREE",
		[`repos/${R}/commits/squash/pulls`]: "head",
		[`repos/${R}/git/commits/head`]: "TREE",
		[`repos/${R}/actions/workflows/ci.yml/runs?head_sha=head&event=pull_request&status=success`]: "CI",
	};
	const tested = (answers: Record<string, string>) =>
		run(["scripts/ci-tested.ts", R, "squash"], { GH: fakeGh(answers) });

	test("same tree as a PR head with a green run: tested", () => {
		expect(tested(base)).toEqual({ code: 0, out: "true", err: "" });
	});

	test("tree differs (merged while behind main): full run", () => {
		expect(tested({ ...base, [`repos/${R}/git/commits/head`]: "OTHER" }).out).toBe("false");
	});

	test("no green CI run for the PR head: full run", () => {
		const k = `repos/${R}/actions/workflows/ci.yml/runs?head_sha=head&event=pull_request&status=success`;
		expect(tested({ ...base, [k]: "" }).out).toBe("false");
		// A run while CI was off is green and tested nothing.
		expect(tested({ ...base, [k]: "CI [off, nothing tested] 1/merge" }).out).toBe("false");
	});

	test("no merged PR (a direct push): full run", () => {
		expect(tested({ ...base, [`repos/${R}/commits/squash/pulls`]: "" }).out).toBe("false");
	});

	test("an API error: full run, and the job does not fail", () => {
		const { [`repos/${R}/git/commits/head`]: _, ...broken } = base;
		expect(tested(broken)).toMatchObject({ code: 0, out: "false" });
	});
});

describe("ci-passed.ts", () => {
	// A fake `gh` answering call N with answers[N] (the last one repeats); null fails like an API error.
	function seqGh(answers: (string | null)[]) {
		const dir = mkdtempSync(join(tmpdir(), "ci-passed-"));
		const gh = join(dir, "gh.ts");
		const count = JSON.stringify(join(dir, "n"));
		writeFileSync(
			gh,
			`import { existsSync, readFileSync, writeFileSync } from "node:fs";
const n = existsSync(${count}) ? Number(readFileSync(${count}, "utf8")) : 0;
writeFileSync(${count}, String(n + 1));
const answers: (string | null)[] = ${JSON.stringify(answers)};
const out = answers[Math.min(n, answers.length - 1)];
if (out === null) process.exit(1);
console.log(out);
`,
		);
		return gh;
	}
	const passed = (answers: (string | null)[], polls = "5", ...tag: string[]) =>
		run(["scripts/ci-passed.ts", "o/r", "abc", ...tag], {
			GH: seqGh(answers),
			CI_PASSED_POLL_SECS: "0",
			CI_PASSED_MAX_POLLS: polls,
		});
	const URL = "https://github.com/o/r/actions/runs/1";

	test("a green run: passes", () => {
		expect(passed([`completed success ${URL}`]).code).toBe(0);
	});

	test("a failed run: fails and names the conclusion", () => {
		const r = passed([`completed failure ${URL}`]);
		expect(r.code).toBe(1);
		expect(r.err).toContain("failure");
	});

	test("no run yet, then running, then green: waits and passes", () => {
		expect(passed(["", `in_progress null ${URL}`, `completed success ${URL}`]).code).toBe(0);
	});

	test("a green run that left macOS out is not a pass: the release waits for a full one", () => {
		const partial = `completed success ${URL} CI [macOS left out] main`;
		expect(passed([partial], "2").code).toBe(1);
		expect(passed([`${partial}\ncompleted success ${URL} CI`]).code).toBe(0);
	});

	const offRun = `completed success ${URL} CI [off, nothing tested] main`;

	test("CI off: an alpha goes on and says nothing was tested, never that CI passed", () => {
		const r = passed([offRun], "2", "v1.0.0-alpha.3");
		expect(r.code).toBe(0);
		expect(r.out).toBe("CI is off, nothing was tested on abc");
	});

	test.each([["v1.0.0-beta.1"], ["v1.0.0-rc.1"], ["v1.0.0"], [""]])("CI off: tag %p is refused, naming the dispatch", (tag) => {
		const r = passed([offRun], "2", tag);
		expect(r.code).toBe(1);
		expect(r.err).toContain("gh workflow run CI --repo o/r");
	});

	test("a dispatched run that failed stops an alpha although a newer run was off", () => {
		expect(passed([`${offRun}\ncompleted failure ${URL} CI`], "2", "v1.0.0-alpha.3").code).toBe(1);
	});

	test("never a run: fails once the poll budget is spent", () => {
		const r = passed([""], "3");
		expect(r.code).toBe(1);
		expect(r.err).toContain("no completed CI run");
	});

	test("gh errors on every call: never passes", () => {
		expect(passed([null], "2").code).toBe(1);
	});
});
