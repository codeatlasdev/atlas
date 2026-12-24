import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildNews, catalogProblems, idOf, newsProblems, parseNews, plainHeadline, SHOW, tryKey, titleKey, withTry } from "./crew-news-data.ts";
import { readCatalog } from "./crew-news.ts";
import { joinNotes, readNotes } from "./changes.ts";

const FIXTURE = [
  "# Changelog",
  "",
  "## [Unreleased]",
  "### Added",
  "- **Crew: a thing for the next release.** body <!-- areas: crew -->",
  "  Try: Open a crewmate and press Next. <!-- show: server-settings -->",
  "",
  "## [1.5.0-alpha.32] - 2026-12-21",
  "### Added",
  "- **Crew: invite a person with a link.** The owner invites someone (`atlas crew invite`). <!-- areas: crew, desktop, mobile -->",
  "  Try: Open the settings of a crew server, choose People and press Invite. <!-- show: server-people -->",
  "- **Crew: audit lines name the task.** `approval_decision` has `task_id`. <!-- areas: crew -->",
  "  <!-- internal -->",
  "- **Desktop: a new terminal font.** not the crew <!-- areas: desktop -->",
  "- **Crew: one conversation per issue (`session: per_subject`).** body <!-- areas: crew, desktop -->",
  "  Try: Open an automation, choose One conversation per issue and run it twice on one issue.",
  "### Fixed",
  "- **Crew: a fix.** body <!-- areas: crew -->",
  "",
  "## [1.5.0-alpha.31] - 2026-12-17",
  "### Added",
  "- **Crew: older headline.** body <!-- areas: crew -->",
  "  Try: Press the old button.",
  "- **Crew: an old headline with no try.** body <!-- areas: crew -->",
].join("\n");

const CATALOG = {
  en: {
    crew_news_invite_a_person_with_a_link_title: "Invite a person with a link",
    crew_news_invite_a_person_with_a_link_try: "Open the settings of a crew server, choose People and press Invite.",
    crew_news_one_conversation_per_issue_title: "One conversation per issue",
    crew_news_one_conversation_per_issue_try: "Open an automation, choose One conversation per issue and run it twice on one issue.",
  },
  "pt-BR": {
    crew_news_invite_a_person_with_a_link_title: "Convide uma pessoa com um link",
    crew_news_invite_a_person_with_a_link_try: "Abra as configurações de um servidor do crew, escolha Pessoas e pressione Convidar.",
  },
};

describe("the page", () => {
  test("a CHANGELOG with Crew lines gives one try-this per headline, newest first, both languages", () => {
    const data = buildNews(FIXTURE, CATALOG);
    expect(data.releases.map((r) => r.version)).toEqual(["1.5.0-alpha.32", "1.5.0-alpha.31"]);
    const r = data.releases[0]!;
    expect(r.date).toBe("2026-12-21");
    expect(r.entries.map((e) => e.id)).toEqual(["invite_a_person_with_a_link", "one_conversation_per_issue"]);
    expect(r.entries[0]).toEqual({
      id: "invite_a_person_with_a_link",
      title: { en: "Invite a person with a link", "pt-BR": "Convide uma pessoa com um link" },
      try: { en: "Open the settings of a crew server, choose People and press Invite.", "pt-BR": "Abra as configurações de um servidor do crew, escolha Pessoas e pressione Convidar." },
      show: "server-people",
    });
    // Every headline has exactly one Try; a line with no pt-BR message reads in English rather than empty.
    expect(r.entries[1]!.try["pt-BR"]).toBe(r.entries[1]!.try.en);
    expect(r.entries[1]!.show).toBeUndefined();
  });

  test("internal lines, lines about something else, Fixed entries and entries with no Try stay off the page", () => {
    const ids = buildNews(FIXTURE, CATALOG).releases.flatMap((r) => r.entries.map((e) => e.id));
    expect(ids).not.toContain("audit_lines_name_the_task");
    expect(ids).not.toContain("desktop_a_new_terminal_font");
    expect(ids).not.toContain("a_fix");
    expect(ids).not.toContain("an_old_headline_with_no_try");
  });

  test("[Unreleased] is the next release's page only when a development build asks for it", () => {
    expect(buildNews(FIXTURE, CATALOG).releases.some((r) => r.version === "unreleased")).toBe(false);
    const dev = buildNews(FIXTURE, CATALOG, { unreleased: true });
    expect(dev.releases[0]?.version).toBe("unreleased");
    expect(dev.releases[0]?.entries.map((e) => e.id)).toEqual(["a_thing_for_the_next_release"]);
  });

  test("a headline is plain words: no prefix, markup or reference, and keys are short and stable", () => {
    expect(plainHeadline("Crew: one conversation per issue (`session: per_subject`).")).toBe("One conversation per issue");
    expect(plainHeadline("Crew: **bold** [a link](https://x.y) and `code` (#12)")).toBe("Bold a link and code");
    expect(idOf("Invite a person with a link")).toBe("invite_a_person_with_a_link");
    expect(idOf("A reply on an issue your crewmate worked on starts a task, with no mention").length).toBeLessThanOrEqual(48);
    expect(idOf("Ação: é rápida")).toBe("acao_e_rapida");
  });
});

describe("newsProblems", () => {
  test("a Crew headline of the release with no Try fails, naming the line's text", () => {
    const text = ["## [1.5.0-alpha.32]", "### Added", "- **Crew: invite a person with a link.** body <!-- areas: crew -->"].join("\n");
    const problems = newsProblems(text, "1.5.0-alpha.32");
    expect(problems.map((p) => p.line)).toEqual([3]);
    expect(problems[0]!.message).toContain("Crew: invite a person with a link");
    expect(problems[0]!.message).toContain("Try:");
    expect(problems[0]!.message).toContain("internal");
  });

  test("internal passes, a Try passes, Fixed and non-Crew entries need none, other sections are not judged", () => {
    expect(newsProblems(FIXTURE, "1.5.0-alpha.32")).toEqual([]);
    // 1.5.0-alpha.31 has a headline with no Try, but it is not the release being checked.
    expect(newsProblems(FIXTURE, "1.5.0-alpha.32").some((p) => p.message.includes("old headline"))).toBe(false);
    expect(newsProblems(FIXTURE, "1.5.0-alpha.31").map((p) => p.line)).toEqual([FIXTURE.split("\n").findIndex((l) => l.includes("an old headline")) + 1]);
    expect(newsProblems(FIXTURE, "Unreleased")).toEqual([]);
  });

  test("with no release named only the syntax is judged, so a PR that adds a headline is not blocked", () => {
    const text = ["## [Unreleased]", "### Added", "- **Crew: x.** body <!-- areas: crew -->"].join("\n");
    expect(newsProblems(text)).toEqual([]);
  });

  test("an unknown show id, an empty Try, a Try on an entry about something else and Try with internal are named", () => {
    const text = [
      "## [Unreleased]",
      "### Added",
      "- **Crew: a.** body <!-- areas: crew -->",
      "  Try: Do it. <!-- show: nowhere -->",
      "- **Crew: b.** body <!-- areas: crew -->",
      "  Try:",
      "- **Desktop: c.** body <!-- areas: desktop -->",
      "  Try: Do it.",
      "- **Crew: d.** body <!-- areas: crew -->",
      "  Try: Do it.",
      "  <!-- internal -->",
    ].join("\n");
    const p = newsProblems(text);
    expect(p.map((x) => x.line)).toEqual([3, 5, 7, 9]);
    expect(p[0]!.message).toContain("nowhere");
    expect(p[0]!.message).toContain(Object.keys(SHOW).join(", "));
    expect(p[1]!.message).toContain("no text");
    expect(p[2]!.message).toContain("not about the crew");
    expect(p[3]!.message).toContain("internal");
  });

  test("two entries of one section that would share a translation key are named; the same headline in two versions is fine", () => {
    const text = [
      "## [1.0.0]",
      "### Added",
      "- **Crew: same.** a <!-- areas: crew -->",
      "  Try: One.",
      "- **Crew: same!** b <!-- areas: crew -->",
      "  Try: Two.",
      "## [0.9.0]",
      "### Added",
      "- **Crew: same.** c <!-- areas: crew -->",
      "  Try: Three.",
    ].join("\n");
    expect(newsProblems(text).map((p) => p.line)).toEqual([5]);
  });
});

describe("the catalog", () => {
  const entries = withTry(parseNews(FIXTURE), "1.5.0-alpha.32");

  test("an entry with a Try line and no message says the command that adds it", () => {
    const p = catalogProblems(entries, {});
    expect(p.length).toBe(4);
    expect(p[0]!.message).toContain("bun run i18n:add crew_news_invite_a_person_with_a_link_title");
  });

  test("English that drifted from the CHANGELOG is named, so pt-BR is retranslated", () => {
    const p = catalogProblems(entries, { ...CATALOG.en, [tryKey("invite_a_person_with_a_link")]: "Old words." });
    expect(p.map((x) => x.line)).toEqual([entries[0]!.line]);
    expect(p[0]!.message).toContain("make them equal");
  });

  test("a catalog that mirrors the CHANGELOG has no problem", () => {
    expect(catalogProblems(entries, CATALOG.en)).toEqual([]);
    expect(titleKey("x")).toBe("crew_news_x_title");
  });
});

describe("this repository", () => {
  const root = `${import.meta.dir}/..`;

  // The released sections and what the notes (changes/) will add to the next one.
  const written = async () => joinNotes(await Bun.file(`${root}/CHANGELOG.md`).text(), readNotes(root).notes, "Unreleased").text;

  test("the Try lines of CHANGELOG.md and the notes are well formed", async () => {
    expect(newsProblems(await written()).map((p) => `${p.line}: ${p.message}`)).toEqual([]);
  });

  test("every Try line and headline is a message of i18n/messages/crew_news with the same English, and pt-BR has it too", async () => {
    const catalog = await readCatalog(root);
    const entries = withTry(parseNews(await written()));
    expect(catalogProblems(entries, catalog.en).map((p) => p.message)).toEqual([]);
    const missing = entries.flatMap((e) => [titleKey(e.id), tryKey(e.id)]).filter((k) => catalog["pt-BR"][k] === undefined);
    expect(missing).toEqual([]);
  });
});

// The command the release runs (scripts/release.sh before it tags, the release workflow on the tagged commit).
describe("crew-news.ts check", () => {
  function checkout(changelog: string, en: Record<string, string>) {
    const root = mkdtempSync(join(tmpdir(), "crew-news-"));
    mkdirSync(join(root, "i18n/messages/crew_news"), { recursive: true });
    writeFileSync(join(root, "CHANGELOG.md"), changelog);
    writeFileSync(join(root, "i18n/messages/crew_news/en.json"), JSON.stringify(en));
    return root;
  }
  const run = (root: string, version: string) => Bun.spawnSync(["bun", `${import.meta.dir}/crew-news.ts`, "check", version, "--root", root], { stderr: "pipe" });

  test("a release whose user-visible Crew line has no Try fails with the line's text; internal passes", () => {
    const text = ["## [1.0.0] - 2026-12-21", "### Added", "- **Crew: invite a person with a link.** body <!-- areas: crew -->", "- **Crew: audit lines.** body <!-- areas: crew -->", "  <!-- internal -->"].join("\n");
    const r = run(checkout(text, {}), "1.0.0");
    expect(r.exitCode).toBe(1);
    const err = r.stderr.toString();
    expect(err).toContain("Crew: invite a person with a link");
    expect(err).not.toContain("audit lines");
  });

  test("a complete release passes, and the same lines in a version that is not the one released are not judged", () => {
    const text = ["## [1.0.0] - 2026-12-21", "### Added", "- **Crew: invite a person with a link.** body <!-- areas: crew -->", "  Try: Press Invite.", "## [0.9.0]", "### Added", "- **Crew: old.** b <!-- areas: crew -->"].join("\n");
    const root = checkout(text, { crew_news_invite_a_person_with_a_link_title: "Invite a person with a link", crew_news_invite_a_person_with_a_link_try: "Press Invite." });
    expect(run(root, "v1.0.0").exitCode).toBe(0);
    expect(run(root, "0.9.0").exitCode).toBe(1);
  });

  test("a Try line with no catalog message names the command that adds it; a missing version section is named", () => {
    const text = ["## [1.0.0]", "### Added", "- **Crew: a thing.** b <!-- areas: crew -->", "  Try: Do it."].join("\n");
    const r = run(checkout(text, {}), "1.0.0");
    expect(r.exitCode).toBe(1);
    expect(r.stderr.toString()).toContain("bun run i18n:add crew_news_a_thing_title");
    expect(run(checkout(text, {}), "2.0.0").stderr.toString()).toContain('no "## [2.0.0]" section');
  });

  test("notes not yet joined are judged as the version's section, naming the note's file", () => {
    const root = checkout("# Changelog\n\n## [Unreleased]\n", {});
    mkdirSync(join(root, "changes"));
    writeFileSync(join(root, "changes/a.md"), "---\nsection: Added\nareas: crew\n---\n**Crew: a thing.** b\n");
    const r = run(root, "1.0.0");
    expect(r.exitCode).toBe(1);
    expect(r.stderr.toString()).toContain("changes/a.md: 1.0.0:");
    expect(r.stderr.toString()).toContain("has no Try line");
  });
});
