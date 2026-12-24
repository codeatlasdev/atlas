import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { joinNotes, readNotes } from "./changes.ts";
import { changelogProblems, missingNote } from "./changelog-lint.ts";

const SCRIPT = join(import.meta.dir, "changes.ts");
const dirs: string[] = [];
afterEach(() => {
	for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

const EMPTY = ["# Changelog", "", "## [Unreleased]", "", "<!-- notes live in changes/ -->", "", "## [1.0.0] - 2026-01-01", "", "- Old.", ""].join("\n");

function checkout(files: Record<string, string> = {}) {
	const root = mkdtempSync(join(tmpdir(), "changes-"));
	dirs.push(root);
	for (const [f, text] of Object.entries({ "CHANGELOG.md": EMPTY, ...files })) {
		mkdirSync(join(root, f, ".."), { recursive: true });
		writeFileSync(join(root, f), text);
	}
	return root;
}
const run = (root: string, ...args: string[]) => {
	const r = Bun.spawnSync([process.execPath, SCRIPT, ...args, "--root", root], { stdout: "pipe", stderr: "pipe" });
	return { code: r.exitCode, out: r.stdout.toString(), err: r.stderr.toString() };
};
const read = (root: string) => readFileSync(join(root, "CHANGELOG.md"), "utf8");
const note = (section: string, areas: string, body: string) => `---\nsection: ${section}\nareas: ${areas}\n---\n${body}\n`;

describe("join", () => {
	test("sections come in a fixed order, entries in file-name order, continuation lines indented", () => {
		const root = checkout({
			"changes/b.md": note("Fixed", "cli", "**B.** b"),
			"changes/c.md": note("Added", "crew, desktop", "**C.** c\nTry: Press it.\n  - nested"),
			"changes/a.md": note("Fixed", "docs", "**A.** a"),
		});
		expect(run(root, "join", "1.1.0", "--date", "2026-02-02").code).toBe(0);
		expect(read(root)).toBe(
			[
				"# Changelog",
				"",
				"## [Unreleased]",
				"",
				"<!-- notes live in changes/ -->",
				"",
				"## [1.1.0] - 2026-02-02",
				"",
				"### Added",
				"",
				"- **C.** c <!-- areas: crew, desktop -->",
				"  Try: Press it.",
				"    - nested",
				"",
				"### Fixed",
				"",
				"- **A.** a <!-- areas: docs -->",
				"- **B.** b <!-- areas: cli -->",
				"",
				"## [1.0.0] - 2026-01-01",
				"",
				"- Old.",
				"",
			].join("\n"),
		);
		expect(readdirSync(join(root, "changes"))).toEqual([]);
		// A second run (a release resumed) changes nothing.
		const before = read(root);
		expect(run(root, "join", "1.1.0").code).toBe(0);
		expect(read(root)).toBe(before);
	});

	test("a section written by hand keeps its introduction and takes the entries under its headings", () => {
		const root = checkout({
			"CHANGELOG.md": EMPTY.replace("## [1.0.0]", "## [1.1.0] - 2026-02-02\n\nIntro.\n\n### Fixed\n\n- Hand.\n\n## [1.0.0]"),
			"changes/a.md": note("Fixed", "cli", "**A.** a"),
			"changes/b.md": note("Added", "cli", "**B.** b"),
		});
		expect(run(root, "join", "1.1.0").code).toBe(0);
		expect(read(root)).toContain("## [1.1.0] - 2026-02-02\n\nIntro.\n\n### Added\n\n- **B.** b <!-- areas: cli -->\n\n### Fixed\n\n- Hand.\n- **A.** a <!-- areas: cli -->\n\n## [1.0.0]");
	});

	test("a note that cannot be read stops the join and nothing is deleted", () => {
		const root = checkout({ "changes/a.md": note("Fixd", "cli", "**A.** a"), "changes/b.md": note("Fixed", "cli", "**B.** b") });
		const r = run(root, "join", "1.1.0");
		expect(r.code).toBe(1);
		expect(r.err).toContain("changes/a.md");
		expect(read(root)).toBe(EMPTY);
		expect(readdirSync(join(root, "changes")).sort()).toEqual(["a.md", "b.md"]);
	});
});

describe("new", () => {
	const args = ["new", "--section", "added", "--areas", "crew,desktop", "--text", "**Crew: a thing.** It does.", "--try", "Press it.", "--show", "server-people"];

	test("writes a note that joins into the entry, and running it again changes nothing", () => {
		const root = checkout();
		const first = run(root, ...args, "--json");
		expect(first.code, first.err).toBe(0);
		expect(JSON.parse(first.out)).toMatchObject({ file: "changes/crew-a-thing.md", status: "written" });
		expect(joinNotes(EMPTY, readNotes(root).notes, "Unreleased").text).toContain(
			"### Added\n\n- **Crew: a thing.** It does. <!-- areas: crew, desktop -->\n  Try: Press it. <!-- show: server-people -->\n",
		);
		expect(JSON.parse(run(root, ...args, "--json").out).status).toBe("unchanged");
		// Another text under the same name is not overwritten.
		const other = run(root, "new", "--section", "added", "--areas", "crew", "--text", "**Crew: a thing.** Other.");
		expect(other.code).toBe(1);
		expect(readFileSync(join(root, "changes/crew-a-thing.md"), "utf8")).toContain("It does.");
	});

	test("--dry-run writes nothing; a missing flag or unknown area is refused", () => {
		const root = checkout();
		expect(run(root, ...args, "--dry-run").code).toBe(0);
		expect(existsSync(join(root, "changes"))).toBe(false);
		expect(run(root, "new", "--section", "added", "--areas", "crew").code).toBe(2);
		const bad = run(root, "new", "--section", "added", "--areas", "crw", "--text", "**A.** a");
		expect(bad.code).toBe(2);
		expect(bad.err).toContain("crw");
	});
});

// A branch from before changes/ still adds its entry to CHANGELOG.md.
describe("import", () => {
	const git = (root: string, ...a: string[]) => {
		const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...a], {
			cwd: root,
			stdout: "pipe",
			stderr: "pipe",
			env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" },
		});
		return { code: r.exitCode, out: r.stdout.toString() };
	};
	const commit = (root: string, message: string) => {
		git(root, "add", "-A");
		git(root, "commit", "-q", "-m", message);
	};
	const old = EMPTY.replace("<!-- notes live in changes/ -->", "### Fixed\n\n- **Kept.** k <!-- areas: cli -->");

	function branchThatEdits(union: boolean) {
		const root = checkout({ "CHANGELOG.md": old, ...(union ? { ".gitattributes": "CHANGELOG.md merge=union\n" } : {}) });
		git(root, "init", "-q", "-b", "main");
		commit(root, "init");
		git(root, "switch", "-q", "-c", "feat/x");
		writeFileSync(join(root, "CHANGELOG.md"), old.replace("### Fixed\n\n", "### Fixed\n\n- **Mine.** m <!-- areas: desktop -->\n  Try: Press it.\n"));
		commit(root, "feat: mine");
		git(root, "switch", "-q", "main");
		// main moves the entries into notes, as this change does.
		writeFileSync(join(root, "CHANGELOG.md"), EMPTY);
		mkdirSync(join(root, "changes"), { recursive: true });
		writeFileSync(join(root, "changes/0001-kept.md"), note("Fixed", "cli", "**Kept.** k"));
		commit(root, "chore: notes");
		git(root, "switch", "-q", "feat/x");
		return root;
	}

	for (const [name, union] of [["stopped on a conflict", false], ["merged by the old union driver", true]] as const) {
		test(`after a merge of main ${name}, its entry becomes a note and CHANGELOG.md is main's`, () => {
			const root = branchThatEdits(union);
			git(root, "merge", "--no-edit", "main");
			const r = run(root, "import", "--base", "main", "--json");
			expect(r.code, r.err).toBe(0);
			expect(JSON.parse(r.out).notes).toEqual([{ file: "changes/mine.md", status: "written" }]);
			expect(read(root)).toBe(EMPTY);
			expect(readFileSync(join(root, "changes/mine.md"), "utf8")).toBe(note("Fixed", "desktop", "**Mine.** m\nTry: Press it."));
			expect(JSON.parse(run(root, "import", "--base", "main", "--json").out).notes).toEqual([]);
		});
	}

	// Main itself got a hand-written entry (#1454) before the notes landed: it is the base that carries it.
	test("an entry the base still carries in CHANGELOG.md becomes a note, and [Unreleased] stays empty", () => {
		const root = checkout({ "CHANGELOG.md": old });
		git(root, "init", "-q", "-b", "main");
		commit(root, "init");
		git(root, "switch", "-q", "-c", "notes");
		writeFileSync(join(root, "CHANGELOG.md"), EMPTY);
		mkdirSync(join(root, "changes"), { recursive: true });
		writeFileSync(join(root, "changes/0001-kept.md"), note("Fixed", "cli", "**Kept.** k"));
		commit(root, "chore: notes");
		git(root, "switch", "-q", "main");
		writeFileSync(join(root, "CHANGELOG.md"), old.replace("### Fixed\n\n", "### Fixed\n\n- **Theirs.** t <!-- areas: desktop -->\n").replace("- Old.", "- Old, corrected."));
		commit(root, "fix: theirs");
		git(root, "switch", "-q", "notes");
		git(root, "merge", "--no-edit", "main");
		const r = run(root, "import", "--base", "main", "--json");
		expect(r.code, r.err).toBe(0);
		expect(JSON.parse(r.out).notes).toEqual([{ file: "changes/theirs.md", status: "written" }]);
		expect(read(root)).toBe(EMPTY.replace("- Old.", "- Old, corrected."));
	});
});

describe("lint", () => {
	test("an entry written under [Unreleased] is refused with the command to run instead", () => {
		const problems = changelogProblems("## [Unreleased]\n\n### Fixed\n\n- **A.** a <!-- areas: cli -->\n");
		expect(problems.map((p) => p.line)).toEqual([3]);
		expect(problems[0]?.message).toContain("bun run change:new");
		expect(problems[0]?.message).toContain("bun run change:import");
	});

	test("the release commit, entries in a version section and an empty [Unreleased], passes", () => {
		const root = checkout({ "changes/a.md": note("Fixed", "cli", "**A.** a") });
		run(root, "join", "1.1.0");
		expect(changelogProblems(read(root))).toEqual([]);
	});

	test("product code changed with no note is said; tests only, or with a note, is not", () => {
		expect(missingNote(["crates/atlas-cli/src/main.rs"])).toBeString();
		expect(missingNote(["apps/desktop/src/lib/App.svelte"])).toBeString();
		expect(missingNote(["apps/desktop/src/lib/App.test.ts", "crates/atlas-host/src/crew/tests/a.rs", "docs/cli.md"])).toBeNull();
		expect(missingNote(["crates/atlas-cli/src/main.rs", "changes/a.md"])).toBeNull();
	});
});
