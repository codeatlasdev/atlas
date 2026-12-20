// CHANGELOG.md problems the eye misses and a merge creates.
//
// `CHANGELOG.md merge=union` (.gitattributes) keeps both sides of every hunk, so when two branches edit the
// same entry the file ends up with two (or three) versions of it, and a heading can be repeated. The release
// notes are cut from these sections verbatim. Incident (1.5.0-alpha.26 notes, 2026-11-16): `## [Unreleased]`
// held the "per-crewmate isolation" entry three times, at three stages of its text, and "Linux: one title
// row" twice; one copy also linked `[#437](…/issues/443)`.

import { AREAS, readAreas } from "./changelog-areas.ts";
import { newsProblems } from "./crew-news-data.ts";

export type Problem = { line: number; message: string };

/**
 * - an entry title or a `###` heading twice in one `## [version]` section (a union merge kept both sides); an
 *   entry without a bold title is keyed by its first sentence (up to the first `. `), since the copies a merge
 *   keeps differ after it;
 * - an entry of `[Unreleased]` whose first line does not end in `<!-- areas: a, b -->` with known areas (the
 *   Crew's What's new reads them; see `changelog-areas.ts`). Released sections predate the marker;
 * - a link whose label is `#N` while its URL points to another issue or pull request number.
 *
 * Run as a script it also judges the `Try:` lines under Crew headlines (`crew-news.ts`, "What's new in the Crew").
 */
export function changelogProblems(text: string): Problem[] {
  const problems: Problem[] = [];
  let section = "";
  let seen = new Map<string, number>();
  text.split("\n").forEach((line, i) => {
    const n = i + 1;
    if (line.startsWith("## ")) {
      section = line.slice(3).trim();
      seen = new Map();
      return;
    }
    // A heading starts a new subsection, but a repeated one in the same version is a merge leftover; an entry
    // is keyed by its bold lead (`- **Title.** body`), else by its first sentence (`- Crew: audit lines name
    // the task. body`; a period inside a name like `crew.rs` does not end it).
    const key = line.startsWith("### ")
      ? line.trim()
      : (/^- \*\*(.+?)\*\*/.exec(line)?.[1] ?? /^- (.+?)(?:\. |\.$)/.exec(line)?.[1] ?? null);
    if (key !== null && section) {
      const first = seen.get(key);
      if (first !== undefined) {
        problems.push({ line: n, message: `${section}: "${key.slice(0, 80)}" again (first at line ${first})` });
      } else {
        seen.set(key, n);
      }
    }
    if (/^unreleased$/i.test(section.replace(/^\[|\]$/g, "")) && line.startsWith("- ")) {
      const why = areasProblem(line);
      if (why) problems.push({ line: n, message: `${section}: ${why}: "${line.slice(0, 80)}"` });
    }
    for (const m of line.matchAll(/\[#(\d+)\]\(https:\/\/github\.com\/[^)\s]+\/(?:issues|pull)\/(\d+)\)/g)) {
      if (m[1] !== m[2]) {
        problems.push({ line: n, message: `link labelled #${m[1]} points to #${m[2]}` });
      }
    }
  });
  return problems;
}

const VALID = `end its first line with <!-- areas: crew, desktop --> using only ${AREAS.join(", ")}`;

/** What is wrong with the areas marker of an entry's first line, or null. */
function areasProblem(line: string): string | null {
  const found = readAreas(line);
  if (!found) return `entry has no areas (${VALID})`;
  if (found.unknown.length) return `unknown area ${found.unknown.join(", ")} (${VALID})`;
  if (found.areas.length === 0) return `the areas marker is empty (${VALID})`;
  if (!/<!--\s*areas:[^>]*-->\s*$/.test(line)) return `the areas marker is not at the end of the line (${VALID})`;
  return null;
}

if (import.meta.main) {
  const path = process.argv[2] ?? "CHANGELOG.md";
  const text = await Bun.file(path).text();
  // The Try lines under a Crew headline (the syntax, everywhere; a release also needs every headline to have one: crew-news.ts check).
  const problems = [...changelogProblems(text), ...newsProblems(text)];
  for (const p of problems) console.error(`${path}:${p.line}: ${p.message}`);
  process.exit(problems.length ? 1 : 0);
}
