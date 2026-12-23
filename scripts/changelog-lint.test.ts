import { describe, expect, test } from "bun:test";
import { AREAS } from "./changelog-areas.ts";
import { changelogProblems } from "./changelog-lint.ts";
import { readNotes } from "./changes.ts";

describe("changelogProblems", () => {
  test("a link labelled with one number that points to another is flagged", () => {
    const text = [
      "## [1.0.0]",
      "- **A.** ([#437](https://github.com/o/r/issues/443)), ([#12](https://github.com/o/r/pull/12))",
    ].join("\n");
    expect(changelogProblems(text)).toEqual([{ line: 2, message: "link labelled #437 points to #443" }]);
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
