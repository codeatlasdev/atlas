// Tests for the CI gate scripts: they decide whether a push to main skips its tests and whether a pull
// request title is accepted, so a wrong answer either ships untested code or blocks every PR.
import { shArgv } from "./sh";
import { describe, expect, test } from "bun:test";
import { chmodSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = join(import.meta.dir, "..");

function run(cmd: string[], env: Record<string, string> = {}) {
	const p = Bun.spawnSync(cmd[0].endsWith(".sh") ? shArgv(cmd[0], ...cmd.slice(1)) : cmd, { cwd: root, env: { ...process.env, ...env } });
	return { code: p.exitCode, out: p.stdout.toString().trim(), err: p.stderr.toString() };
}

describe("check-pr-title.sh", () => {
	const title = (t: string) => run(["scripts/check-pr-title.sh", t]).code;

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

describe("ci-tested.sh", () => {
	// A fake `gh api` answering from a table keyed by the URL path; anything else fails like an API error.
	function fakeGh(answers: Record<string, string>) {
		const dir = mkdtempSync(join(tmpdir(), "ci-tested-"));
		const gh = join(dir, "gh");
		const cases = Object.entries(answers)
			.map(([path, out]) => `  ${JSON.stringify(path)}) printf '%s\\n' ${JSON.stringify(out)} ;;`)
			.join("\n");
		writeFileSync(gh, `#!/usr/bin/env bash\ncase "$2" in\n${cases}\n  *) exit 1 ;;\nesac\n`);
		chmodSync(gh, 0o755);
		return gh;
	}
	const R = "o/r";
	const base = {
		[`repos/${R}/rules/branches/main`]: "0",
		[`repos/${R}/git/commits/squash`]: "TREE",
		[`repos/${R}/commits/squash/pulls`]: "head",
		[`repos/${R}/git/commits/head`]: "TREE",
		[`repos/${R}/actions/workflows/ci.yml/runs?head_sha=head&event=pull_request&status=success`]: "1",
	};
	const tested = (answers: Record<string, string>) =>
		run(["scripts/ci-tested.sh", R, "squash"], { GH: fakeGh(answers), GITHUB_REF_NAME: "main" });
	const queueRule = { [`repos/${R}/rules/branches/main`]: "1" };
	const queueRun = { [`repos/${R}/actions/workflows/ci.yml/runs?head_sha=squash&event=merge_group&status=success`]: "1" };

	test("same tree as a PR head with a green run: tested", () => {
		expect(tested(base)).toEqual({ code: 0, out: "true", err: "" });
	});

	test("a green merge queue run of the commit itself: tested", () => {
		expect(tested({ ...queueRule, ...queueRun }).out).toBe("true");
	});

	// With a queue the pull request run leaves macOS out, so it must not stand in for a commit the queue did not test.
	test("a queue on the branch and no queue run of the commit (bypass merge): full run", () => {
		expect(tested({ ...base, ...queueRule }).out).toBe("false");
	});

	test("the branch rules cannot be read: full run", () => {
		const { [`repos/${R}/rules/branches/main`]: _, ...unknown } = base;
		expect(tested(unknown).out).toBe("false");
	});

	test("tree differs (merged while behind main): full run", () => {
		expect(tested({ ...base, [`repos/${R}/git/commits/head`]: "OTHER" }).out).toBe("false");
	});

	test("no green CI run for the PR head: full run", () => {
		const k = `repos/${R}/actions/workflows/ci.yml/runs?head_sha=head&event=pull_request&status=success`;
		expect(tested({ ...base, [k]: "0" }).out).toBe("false");
	});

	test("no merged PR (a direct push): full run", () => {
		expect(tested({ ...base, [`repos/${R}/commits/squash/pulls`]: "" }).out).toBe("false");
	});

	test("an API error: full run, and the job does not fail", () => {
		const { [`repos/${R}/git/commits/head`]: _, ...broken } = base;
		expect(tested(broken)).toMatchObject({ code: 0, out: "false" });
	});
});

describe("ci-mac.sh", () => {
	function mac(answers: Record<string, string>, event: string) {
		const dir = mkdtempSync(join(tmpdir(), "ci-mac-"));
		const gh = join(dir, "gh");
		const cases = Object.entries(answers)
			.map(([path, out]) => `  ${JSON.stringify(path)}) printf '%s\\n' ${JSON.stringify(out)} ;;`)
			.join("\n");
		writeFileSync(gh, `#!/usr/bin/env bash\ncase "$2" in\n${cases}\n  *) exit 1 ;;\nesac\n`);
		chmodSync(gh, 0o755);
		return run(["scripts/ci-mac.sh", "o/r", event, "main", "7"], { GH: gh }).out;
	}
	const queue = { "repos/o/r/rules/branches/main": "1", "repos/o/r/issues/7": "0" };

	test("a pull request of a branch with a queue leaves macOS to the queue", () => {
		expect(mac(queue, "pull_request")).toBe("false");
	});
	test("the label asks for it on the pull request", () => {
		expect(mac({ ...queue, "repos/o/r/issues/7": "1" }, "pull_request")).toBe("true");
	});
	test("without a queue, and in the queue, a push or a dispatch, macOS runs", () => {
		expect(mac({ ...queue, "repos/o/r/rules/branches/main": "0" }, "pull_request")).toBe("true");
		for (const event of ["merge_group", "push", "workflow_dispatch"]) expect(mac(queue, event)).toBe("true");
	});
	test("an API error runs macOS rather than skip it", () => {
		expect(mac({}, "pull_request")).toBe("true");
		expect(mac({ "repos/o/r/rules/branches/main": "1" }, "pull_request")).toBe("true");
	});
});

describe("ci-passed.sh", () => {
	// A fake `gh` answering call N with answers[N] (the last one repeats); null fails like an API error.
	function seqGh(answers: (string | null)[]) {
		const dir = mkdtempSync(join(tmpdir(), "ci-passed-"));
		const gh = join(dir, "gh");
		const cases = answers
			.map((a, i) => `  ${i}) ${a === null ? "exit 1" : `printf '%b\\n' ${JSON.stringify(a)}`} ;;`)
			.join("\n");
		writeFileSync(
			gh,
			`#!/usr/bin/env bash\nn=$(cat "${dir}/n" 2>/dev/null || echo 0); echo $((n + 1)) > "${dir}/n"\n` +
				`((n > ${answers.length - 1})) && n=${answers.length - 1}\ncase "$n" in\n${cases}\nesac\n`,
		);
		chmodSync(gh, 0o755);
		return gh;
	}
	const passed = (answers: (string | null)[], polls = "5") =>
		run(["scripts/ci-passed.sh", "o/r", "abc"], {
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

	test("never a run: fails once the poll budget is spent", () => {
		const r = passed([""], "3");
		expect(r.code).toBe(1);
		expect(r.err).toContain("no completed CI run");
	});

	test("gh errors on every call: never passes", () => {
		expect(passed([null], "2").code).toBe(1);
	});
});
