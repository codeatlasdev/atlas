import { describe, expect, test } from "bun:test";
import { AREAS } from "./changelog-areas.ts";
import { changelogProblems } from "./changelog-lint.ts";

const lines = (s: string) => changelogProblems(s).map((p) => p.line);

describe("changelogProblems", () => {
  // Incident (1.5.0-alpha.26 notes): the union merge driver left three versions of one entry in Unreleased.
  test("an entry kept twice by a merge is flagged where the copy is", () => {
    const text = [
      "## [1.5.0-alpha.26]",
      "### Fixed",
      "- **Isolation is on.** The newest text, ten fixes.",
      "- **Other.** body",
      "- **Isolation is on.** An older text, six fixes.",
    ].join("\n");
    expect(lines(text)).toEqual([5]);
  });

  // Incident (#1082): a union merge kept two versions of an entry that has no bold title; only the first
  // sentence was the same, the rest had grown, so the full lines differ.
  test("an entry without a bold title kept twice is flagged where the older copy is", () => {
    const text = [
      "## [1.5.0-alpha.26]",
      "- Crew: approvals are bound to the exact action (#688). A held call has an `action_hash`.",
      "- Crew: audit lines name the task, the person and the rule. `approval_decision` has `task_id`, `actor` and `rule`; `tool_call` has `result_digest`. Desktop and Mobile show the new kinds.",
      "- Crew: every task can carry a `run` record (`crewmate_tasks`): the task it was derived from.",
      "- Crew: audit lines name the task, the person and the rule. `approval_decision` has `task_id`, `actor` and `rule`; a phone's commands are audited as the phone's. Desktop and Mobile show the new kinds.",
    ].join("\n");
    const problems = changelogProblems(text);
    expect(problems.map((p) => p.line)).toEqual([5]);
    expect(problems[0]?.message).toContain("first at line 3");
  });

  test("the same first sentence in two versions, or a period inside a name, is not a duplicate", () => {
    const text = [
      "## [1.1.0]",
      "- Crew: audit lines name the task. a",
      "- Update `crew.rs` and `crew.json` first. b",
      "- Update `crew.rs` and `agui.json` first. c",
      "## [1.0.0]",
      "- Crew: audit lines name the task. b",
    ].join("\n");
    expect(changelogProblems(text)).toEqual([]);
  });

  test("the same title in two versions is not a duplicate", () => {
    const text = ["## [1.1.0]", "- **Faster start.** a", "## [1.0.0]", "- **Faster start.** b"].join("\n");
    expect(changelogProblems(text)).toEqual([]);
  });

  test("a heading repeated inside one version is flagged", () => {
    const text = ["## [1.0.0]", "### Fixed", "- **A.** a", "### Fixed", "- **B.** b"].join("\n");
    expect(lines(text)).toEqual([4]);
  });

  test("a link labelled with one number that points to another is flagged", () => {
    const text = [
      "## [1.0.0]",
      "- **A.** ([#437](https://github.com/o/r/issues/443)), ([#12](https://github.com/o/r/pull/12))",
    ].join("\n");
    expect(changelogProblems(text)).toEqual([{ line: 2, message: "link labelled #437 points to #443" }]);
  });

  // #1320: What's new in the Crew reads the areas of each entry; an entry without them would never reach it.
  describe("areas of an [Unreleased] entry", () => {
    test("an entry with no marker is flagged on its own line, naming it", () => {
      const text = [
        "## [Unreleased]",
        "### Added",
        "- **Crew: a thing.** body <!-- areas: crew -->",
        "- **Desktop: a crewmate creator.** it does x.",
      ].join("\n");
      const problems = changelogProblems(text);
      expect(problems.map((p) => p.line)).toEqual([4]);
      expect(problems[0]?.message).toContain("Desktop: a crewmate creator");
      expect(problems[0]?.message).toContain("<!-- areas:");
    });

    test("an area that does not exist is flagged with the valid ones", () => {
      const text = ["## [Unreleased]", "### Fixed", "- **A.** b <!-- areas: crew, desktp -->"].join("\n");
      const problems = changelogProblems(text);
      expect(problems.map((p) => p.line)).toEqual([3]);
      expect(problems[0]?.message).toContain("desktp");
      expect(problems[0]?.message).toContain(AREAS.join(", "));
    });

    test("the marker must end the first line: one on a later line does not count", () => {
      const text = ["## [Unreleased]", "### Fixed", "- **A.** b", "  more text <!-- areas: crew -->"].join("\n");
      expect(lines(text)).toEqual([3]);
    });

    test("an empty list is flagged", () => {
      expect(lines(["## [Unreleased]", "### Fixed", "- **A.** b <!-- areas: -->"].join("\n"))).toEqual([3]);
    });

    test("every entry of every subsection is checked, nested bullets are not entries", () => {
      const text = [
        "## [Unreleased]",
        "### Added",
        "- **A.** b <!-- areas: cli -->",
        "  - a nested point",
        "### Fixed",
        "- plain entry without a title",
      ].join("\n");
      expect(lines(text)).toEqual([6]);
    });

    test("released sections predate the markers and are not checked", () => {
      expect(changelogProblems(["## [1.0.0]", "### Added", "- **A.** b"].join("\n"))).toEqual([]);
    });

    test("the list Atlas Desktop reads is this one", async () => {
      const src = await Bun.file(`${import.meta.dir}/../apps/desktop/src/lib/updates.ts`).text();
      const list = /export const AREAS = \[([^\]]*)\]/.exec(src)![1]!.match(/"([a-z]+)"/g)!.map((s) => s.slice(1, -1));
      expect(list).toEqual([...AREAS]);
    });
  });

  test("the repository's CHANGELOG.md is clean", async () => {
    const problems = changelogProblems(await Bun.file(`${import.meta.dir}/../CHANGELOG.md`).text());
    expect(problems.map((p) => `CHANGELOG.md:${p.line}: ${p.message}`)).toEqual([]);
  });
});
