// `bun run status` run as a command against a real clone and a fake gh that answers in gh's own shapes.
import { afterAll, describe, expect, test } from "bun:test";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Status } from "./status.ts";
import { decideNext, type Facts } from "./status-decide.ts";
import { fixture } from "./wt-fixture.ts";

const r = fixture();
afterAll(() => r.remove());

/** A worktree on a new branch from the first main, with `file` committed. */
const branch = (name: string, file: string, text: string) => {
	const dir = join(r.root, name);
	r.git(r.main, "worktree", "add", "-q", "-b", name, dir, "main");
	r.commit(dir, file, text);
	return dir;
};
const squashed = branch("squashed", "s.txt", "done\n");
branch("conflict", "a.txt", "mine\n");
const red = branch("red", "r.txt", "red\n");
r.git(red, "push", "-q", "origin", "red");
const redHead = r.git(red, "rev-parse", "HEAD");
r.commit(r.main, "s.txt", "done\n");
r.commit(r.main, "a.txt", "theirs\n");
r.git(r.main, "push", "-q", "origin", "main");

const check = (name: string, conclusion: string, job: number, status = "COMPLETED") => ({ __typename: "CheckRun", name, status, conclusion, detailsUrl: `https://github.com/o/r/actions/runs/7/job/${job}`, startedAt: "2026-12-23T00:00:00Z" });
const pr = { number: 5, url: "u", headRefName: "red", headRefOid: redHead, isDraft: false, mergeable: "MERGEABLE", isCrossRepository: false, author: { login: "me" }, statusCheckRollup: [check("Lint", "SUCCESS", 1), check("Rust", "FAILURE", 2), check("Mac", "", 3, "IN_PROGRESS"), check("CI", "FAILURE", 4)] };
const gh = join(r.root, "gh.ts");
writeFileSync(
	gh,
	`const a = process.argv.slice(2).join(" ");
if (process.env.GH_DOWN) { console.error("error connecting to api.github.com"); process.exit(1); }
if (a.startsWith("pr list --state open")) console.log(${JSON.stringify(JSON.stringify([pr]))});
else if (a.startsWith("pr list --state merged") || a.startsWith("run list")) console.log("[]");
else if (a.includes("/annotations")) console.log(JSON.stringify(["Process completed with exit code 101."]));
else if (a.includes("/actions/jobs/2/logs")) console.log("2026-12-23T00:00:01Z FAIL settings · button gone\\n2026-12-23T00:00:02Z ##[error]Process completed with exit code 1.");
else { console.error("unexpected: " + a); process.exit(1); }`,
);

const status = (env: Record<string, string> = {}) => {
	const p = Bun.spawnSync([process.execPath, join(import.meta.dir, "status.ts"), "--json"], { cwd: r.main, env: { ...process.env, GH: gh, ...env }, stdout: "pipe", stderr: "pipe" });
	const s = JSON.parse(p.stdout.toString()) as Status;
	return { code: p.exitCode, s, row: (b: string) => s.rows.find((x) => x.branch === b)! };
};

describe("bun run status", () => {
	test("says what each branch needs, and exits 1 because something waits on a person", () => {
		const { code, row } = status();
		expect(row("squashed")).toMatchObject({ onMain: "yes", next: "bun run wt:done squashed", needsPerson: false });
		expect(row("squashed").worktree!.path).toBe(squashed);
		expect(row("conflict")).toMatchObject({ conflicts: ["a.txt"], needsPerson: true });
		expect(row("conflict").next).toContain("merge origin/main");
		expect(row("red")).toMatchObject({ behind: 2, next: "bun run ci:fails --pr 5", needsPerson: true });
		expect(row("red").ci).toMatchObject({ state: "red", job: "Rust", line: "FAIL settings · button gone", pending: ["Mac"], head: redHead });
		expect(code).toBe(1);
	}, 60_000);

	test("GitHub down: the pull request and CI are reported unread, never absent", () => {
		const { s, row } = status({ GH_DOWN: "1" });
		expect(s.errors.join()).toContain("error connecting");
		expect(row("red")).toMatchObject({ next: "gh auth status", why: "could not read GitHub" });
		expect(row("red").ci).toBeUndefined();
	}, 60_000);
});

describe("the one next command", () => {
	const tree = { path: "/w", main: false, lock: "owner=session:x", mine: false, processes: 0, dirty: 0, unpushed: 0 };
	const base: Facts = { branch: "b", worktree: tree, behind: 0, conflicts: [], onMain: "no", blind: false };
	const ci = { head: "h", pending: [], done: 1, total: 1 };
	const open = { number: 3, isDraft: false, mergeable: "MERGEABLE" as const };
	const cases: [string, Partial<Facts>, string | null, boolean][] = [
		["a lost runner is rerun, by anyone", { pr: open, ci: { ...ci, state: "lost", runId: 9 } }, "gh run rerun 9 --failed", false],
		["green but behind goes to the land queue", { pr: open, ci: { ...ci, state: "green" }, behind: 2 }, "bun run land add 3", false],
		["green and up to date waits for a maintainer", { pr: open, ci: { ...ci, state: "green" } }, "bun run pr:merge 3 --dry-run --json", true],
		["a run without macOS does not count for a merge", { pr: open, ci: { ...ci, state: "green", partial: true } }, "gh workflow run CI --ref b", false],
		["unpushed work nobody holds needs a person", { worktree: { ...tree, lock: undefined, unpushed: 1 } }, "git -C /w push -u origin b", true],
		["landed work of someone else is left to them", { onMain: "yes" }, null, false],
		["uncommitted work comes before removing", { onMain: "yes", worktree: { ...tree, dirty: 2 } }, "git -C /w status", false],
	];
	test.each(cases)("%s", (_name, facts, next, needsPerson) => {
		expect(decideNext({ ...base, ...facts })).toMatchObject({ next, needsPerson });
	});
});
