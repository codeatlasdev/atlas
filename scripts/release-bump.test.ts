// The release's version bump needs no second test run (release-bump.ts, ci-full.ts): a wrong "yes" publishes code no
// run tested. The bump here is the one the real `daily-release.ts stamp` (git and cargo) writes; GitHub is a fake gh.
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const dir = mkdtempSync(join(tmpdir(), "release-bump-"));
const repo = join(dir, "repo");
let parent = "";
let bump = "";

function sh(...cmd: string[]) {
	const r = Bun.spawnSync(cmd, { cwd: repo, stdout: "pipe", stderr: "pipe" });
	if (r.exitCode !== 0) throw new Error(`${cmd.join(" ")}: ${r.stderr.toString()}`);
	return r.stdout.toString().trim();
}
const put = (file: string, text: string) => {
	mkdirSync(dirname(join(repo, file)), { recursive: true });
	writeFileSync(join(repo, file), text);
};
const commit = (message: string) => {
	sh("git", "add", "-A");
	sh("git", "commit", "-q", "--allow-empty", "-m", message);
	return sh("git", "rev-parse", "HEAD");
};

beforeAll(() => {
	mkdirSync(repo);
	sh("git", "init", "-q");
	for (const [k, v] of [["user.name", "t"], ["user.email", "t@example.com"], ["commit.gpgsign", "false"], ["core.autocrlf", "false"]]) sh("git", "config", k!, v!);
	put("Cargo.toml", '[workspace]\nresolver = "2"\nmembers = ["crates/*"]\n');
	for (const [name, deps] of [["atlas-cli", 'atlas-core = { path = "../atlas-core" }\n'], ["atlas-core", ""]]) {
		put(`crates/${name}/Cargo.toml`, `[package]\nname = "${name}"\nversion = "1.0.0-alpha.1"\nedition = "2021"\n\n[dependencies]\n${deps}`);
		put(`crates/${name}/src/lib.rs`, "\n");
	}
	// A part with its own version and tags: the release leaves it where it is.
	put("crates/atlas-deploy/Cargo.toml", '[package]\nname = "atlas-deploy"\nversion = "0.1.0"\nedition = "2021"\n');
	put("crates/atlas-deploy/src/lib.rs", "\n");
	put("CHANGELOG.md", "# Changelog\n\n## [Unreleased]\n\n## [1.0.0-alpha.1] - 2026-01-01\n\n### Added\n\n- First.\n");
	put("changes/a-fix.md", "---\nsection: Fixed\nareas: cli\n---\n**A fix.** It works.\n");
	sh("cargo", "generate-lockfile", "--offline", "--quiet");
	parent = commit("feat: tested");
	const stamped = Bun.spawnSync([process.execPath, join(import.meta.dir, "daily-release.ts"), "stamp", "1.0.0-alpha.2", "--root", repo], { stderr: "pipe" });
	if (stamped.exitCode !== 0) throw new Error(stamped.stderr.toString());
	bump = commit("not the release's message: nothing is read from it");
});
afterAll(() => rmSync(dir, { recursive: true, force: true }));

/** The bump with one more change on top of the same parent, as one commit. */
function tampered(file: string, edit: (text: string) => string) {
	sh("git", "checkout", "-q", "--detach", bump);
	let before = "";
	try {
		before = readFileSync(join(repo, file), "utf8");
	} catch {}
	put(file, edit(before));
	sh("git", "reset", "-q", "--soft", parent);
	return commit("chore(release): v1.0.0-alpha.2");
}

// A fake `gh api`: answers by URL path; an unknown path fails like an API error.
function fakeGh(answers: Record<string, string>) {
	const gh = join(mkdtempSync(join(dir, "gh-")), "gh.ts");
	writeFileSync(gh, `const out = (${JSON.stringify(answers)} as Record<string, string>)[process.argv[3]!];\nif (out === undefined) process.exit(1);\nconsole.log(out);\n`);
	return gh;
}
function script(name: string, args: string[], answers: Record<string, string>) {
	// What GitHub says of the pushed commit itself: a tree, and no merged pull request (the release pushes it directly).
	if (name === "ci-tested.ts") answers = { [`repos/o/r/git/commits/${args[0]}`]: "BUMP", [`repos/o/r/commits/${args[0]}/pulls`]: "", ...answers };
	const p = Bun.spawnSync([process.execPath, join(import.meta.dir, name), "o/r", ...args], {
		cwd: repo,
		env: { ...process.env, GH: fakeGh(answers), CI_PASSED_POLL_SECS: "0", CI_PASSED_MAX_POLLS: "1" },
	});
	return { code: p.exitCode, out: p.stdout.toString().trim(), err: p.stderr.toString() };
}

const ARM = "skipped\tRust (Linux aarch64 CLI)";
const jobs = (...extra: string[]) => {
	const all = ["success\tPlan", "success\tRust (macOS)", "neutral\tWindows test telemetry (#520)", ...extra];
	return [all.length, ...all].join("\n");
};
const runs = (sha: string, event: string) => `repos/o/r/actions/workflows/ci.yml/runs?head_sha=${sha}&event=${event}&status=success&per_page=30`;
const JOBS = "repos/o/r/actions/runs/7/jobs?filter=latest&per_page=100";
const URL = "https://github.com/o/r/actions/runs/7";
/** `sha` has a dispatched run with these jobs, and no merged pull request. */
const dispatched = (sha: string, list = jobs("success\tRust (Linux aarch64 CLI)"), title = "CI") => ({
	[runs(sha, "workflow_dispatch")]: `7\t${URL}\t${title}`,
	[JOBS]: list,
	[`repos/o/r/commits/${sha}/pulls`]: "",
});
/** `sha` was squash-merged from a pull request head with the same tree, whose run had these jobs. */
const merged = (sha: string, list: string, headTree = "TREE") => ({
	[runs(sha, "workflow_dispatch")]: "",
	[`repos/o/r/commits/${sha}/pulls`]: "head",
	[`repos/o/r/git/commits/${sha}`]: "TREE",
	"repos/o/r/git/commits/head": headTree,
	[runs("head", "pull_request")]: `7\t${URL}\tfix: x`,
	[JOBS]: list,
});

describe("the version bump of a fully tested parent", () => {
	test("moves every crate but the ones with their own version", () => {
		const at = (path: string) => sh("git", "show", `${bump}:${path}`);
		expect(at("crates/atlas-core/Cargo.toml")).toContain('version = "1.0.0-alpha.2"');
		expect(at("crates/atlas-deploy/Cargo.toml")).toContain('version = "0.1.0"');
		expect(at("Cargo.lock")).toContain('name = "atlas-deploy"\nversion = "0.1.0"');
	});

	test("exactly what the release writes: the push skips its tests and the release gate does not wait", () => {
		expect(script("ci-tested.ts", [bump], dispatched(parent)).out).toBe("true");
		const gate = script("ci-passed.ts", [bump], dispatched(parent));
		expect(gate.code).toBe(0);
		expect(gate.out).toContain(URL);
	});

	test("CI off: the candidate of an alpha has no run of its own and its parent says so; a red parent or a beta waits", () => {
		const of = (sha: string) => `repos/o/r/actions/workflows/ci.yml/runs?head_sha=${sha}&per_page=30`;
		const off = { ...dispatched(parent), [runs(parent, "workflow_dispatch")]: "", [of(bump)]: "", [of(parent)]: "success CI [off, nothing tested] main" };
		const gate = (tag: string, api = off) => script("ci-passed.ts", [bump, tag], api);
		expect(gate("v1.0.0-alpha.2")).toMatchObject({ code: 0, out: `CI is off, nothing was tested on ${bump}` });
		expect(gate("v1.0.0-alpha.2", { ...off, [of(parent)]: `failure CI\n${off[of(parent)]}` }).code).toBe(1);
		expect(gate("v1.0.0-beta.1").code).toBe(1);
	});

	test.each([
		["a source file", "crates/atlas-core/src/lib.rs", (t: string) => `${t} `],
		["a new file", "extra.txt", () => "x"],
		["a manifest beyond its version", "crates/atlas-core/Cargo.toml", (t: string) => `${t}\n`],
		["Cargo.lock beyond the versions", "Cargo.lock", (t: string) => `${t}\n`],
		["CHANGELOG.md beyond the joined notes", "CHANGELOG.md", (t: string) => t.replace("- First.", "- First!")],
	])("plus one other change (%s): refused", (_, file, edit) => {
		const sha = tampered(file, edit);
		expect(script("ci-tested.ts", [sha], dispatched(parent)).out).toBe("false");
		expect(script("ci-passed.ts", [sha], dispatched(parent)).code).toBe(1);
	});

	test("its parent's run left macOS out: refused", () => {
		const list = jobs("skipped\tUI gallery").replace("success\tRust (macOS)", "skipped\tRust (macOS)");
		expect(script("ci-tested.ts", [bump], dispatched(parent, list)).out).toBe("false");
	});

	test("an API error: refused", () => {
		const { [JOBS]: _, ...broken } = dispatched(parent);
		expect(script("ci-tested.ts", [bump], broken)).toMatchObject({ code: 0, out: "false" });
		expect(script("ci-passed.ts", [bump], broken).code).toBe(1);
	});
});

describe("ci-full.ts", () => {
	const full = (answers: Record<string, string>) => script("ci-full.ts", ["abc", "main"], answers);

	test("a dispatched run with every job, or the pull request run of the same tree: named", () => {
		for (const answers of [dispatched("abc"), merged("abc", jobs(ARM))]) {
			const r = full(answers);
			expect(r.code).toBe(0);
			expect(r.out).toContain(URL);
		}
	});

	test.each([
		["a job left out by the changed paths", merged("abc", jobs(ARM, "skipped\tMobile app"))],
		["no macOS job", merged("abc", "2\nsuccess\tPlan\nsuccess\tGate")],
		["a pull request head with another tree", merged("abc", jobs(ARM), "OTHER")],
		["a dispatch named as leaving macOS out", dispatched("abc", jobs(), "CI [macOS left out] main")],
		["more jobs than the page holds", dispatched("abc", jobs().replace(/^\d+/, "101"))],
		["an API error", {}],
	])("%s: refused, naming the dispatch", (_, answers) => {
		const r = full(answers);
		expect(r.code).toBe(1);
		expect(r.err).toContain("gh workflow run CI --repo o/r --ref main");
	});
});
