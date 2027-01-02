import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, test } from "bun:test";
import { AREAS } from "./changelog-areas.ts";
import { changelogProblems, commandProblems } from "./changelog-lint.ts";
import { readNotes } from "./changes.ts";

describe("changelogProblems", () => {
  test("a link labelled with one number that points to another is flagged", () => {
    const text = [
      "## [1.0.0]",
      "- **A.** ([#437](https://github.com/o/r/issues/443)), ([#12](https://github.com/o/r/pull/12))",
    ].join("\n");
    expect(changelogProblems(text)).toEqual([{ line: 2, message: "link labelled #437 points to #443" }]);
  });

  // The notes of 1.5.0-alpha.34 told people to run `atlas check` and `atlas land`, which answer "There is no command".
  test("a note that names a command of `atlas work` without `work` is flagged with the right one", () => {
    const said = commandProblems("**`atlas check` and more.** Run `atlas land --dry-run` or `atlas affected`.");
    expect(said.map((p) => p.message)).toEqual([
      "there is no `atlas check`: write `atlas work check`",
      "there is no `atlas land`: write `atlas work land`",
      "there is no `atlas affected`: write `atlas work affected`",
    ]);
  });

  test("real commands, words of earlier releases and a command that is said to be gone pass", () => {
    expect(commandProblems("`atlas work check`, `atlas machine queue status`, `atlas wt new`, `atlas dev lab`, `atlas`, `atlas --help`; `atlas self-update` is gone")).toEqual([]);
  });

  describe("areas", () => {
    test("the list Atlas Desktop reads is this one", async () => {
      const src = await Bun.file(`${import.meta.dir}/../apps/desktop/src/lib/updates.ts`).text();
      const list = /export const AREAS = \[([^\]]*)\]/.exec(src)![1]!.match(/"([a-z]+)"/g)!.map((s) => s.slice(1, -1));
      expect(list).toEqual([...AREAS]);
    });
  });

  test("the repository's CHANGELOG.md and notes are clean", async () => {
    const root = `${import.meta.dir}/..`;
    const problems = changelogProblems(await Bun.file(`${root}/CHANGELOG.md`).text());
    expect(problems.map((p) => `CHANGELOG.md:${p.line}: ${p.message}`)).toEqual([]);
    expect(readNotes(root).problems).toEqual([]);
  });
});

// Incident (1.5.0-alpha.35): eight Crew notes had no Try line, which only the release said, long after they were merged.
test("a waiting Crew note with nothing to try fails the lint, and says so; an internal one passes", () => {
	const root = mkdtempSync(join(tmpdir(), "changelog-lint-"));
	const lint = (body: string) => {
		mkdirSync(join(root, "changes"), { recursive: true });
		writeFileSync(join(root, "CHANGELOG.md"), "# Changelog\n\n## [Unreleased]\n");
		writeFileSync(join(root, "changes/a.md"), `---\nsection: Added\nareas: crew\n---\n**A thing.** It does.${body}\n`);
		const r = Bun.spawnSync(["bun", join(import.meta.dir, "changelog-lint.ts"), join(root, "CHANGELOG.md")]);
		return { code: r.exitCode, out: r.stderr.toString() };
	};
	const missing = lint("");
	expect(missing.code).toBe(1);
	expect(missing.out).toContain("changes/a.md");
	expect(missing.out).toContain("no Try line");
	expect(lint("\nTry: Press it.").out).toContain("no catalog message");
	expect(lint("\n<!-- internal -->").code).toBe(0);
	rmSync(root, { recursive: true });
});
