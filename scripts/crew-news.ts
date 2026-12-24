// `bun scripts/crew-news.ts check <version|unreleased> [--root <checkout>]` fails when a Crew headline of that version has no `Try:` line
// (and is not `<!-- internal -->`), or a Try line or headline is not in the crew_news catalog as the CHANGELOG says it;
// `bun scripts/crew-news.ts build [--out file] [--unreleased]` writes the page's data (what the desktop app bundles and the site renders).
// The format, the rules and the data are in crew-news-data.ts (see there).

import { joinNotes, readNotes } from "./changes.ts";
import { buildNews, catalogProblems, newsProblems, parseNews, withTry, type Catalog } from "./crew-news-data.ts";

/** The catalog files of the crew_news area as the two language maps `buildNews` reads. */
export async function readCatalog(root: string): Promise<{ en: Catalog; "pt-BR": Catalog }> {
  const read = async (lang: string): Promise<Catalog> => {
    const f = Bun.file(`${root}/i18n/messages/crew_news/${lang}.json`);
    return (await f.exists()) ? ((await f.json()) as Catalog) : {};
  };
  return { en: await read("en"), "pt-BR": await read("pt-BR") };
}

if (import.meta.main) {
  const [cmd, ...rest] = process.argv.slice(2);
  const flag = (name: string) => {
    const i = rest.indexOf(name);
    return i >= 0 ? rest[i + 1] : undefined;
  };
  // The checkout whose CHANGELOG.md and i18n/messages are judged: this one, or another (`--root`, the tagged commit a release gate checked out).
  const root = flag("--root") ?? `${import.meta.dir}/..`;
  const path = `${root}/CHANGELOG.md`;
  const changelog = await Bun.file(path).text();
  // Notes not yet joined (changes/) are read as the release will write them: under the version asked for, else [Unreleased].
  const asked = cmd === "check" ? (rest[0] ?? "").replace(/^v/, "") : "";
  const { notes } = readNotes(root);
  const { text, sources } = joinNotes(changelog, notes, asked && !/^unreleased$/i.test(asked) ? asked : "Unreleased");
  if (cmd === "check") {
    // `check 1.5.0-alpha.32` (or `v1.5.0-alpha.32`, or `unreleased`): the release's section must exist and be complete.
    const version = (rest[0] ?? "").replace(/^v/, "");
    if (!version) {
      console.error("usage: bun scripts/crew-news.ts check <version|unreleased> [--root <checkout>]");
      process.exit(2);
    }
    const section = /^unreleased$/i.test(version) ? "Unreleased" : version;
    const entries = parseNews(text);
    const problems = [...newsProblems(text, section), ...catalogProblems(withTry(entries, section), (await readCatalog(root)).en)];
    if (!entries.some((e) => e.section === section) && !text.includes(`## [${section}]`)) problems.push({ line: 1, message: `CHANGELOG has no "## [${section}]" section` });
    for (const p of problems) console.error(`${sources.has(p.line) ? `${root}/${sources.get(p.line)}` : `${path}:${p.line}`}: ${p.message}`);
    if (problems.length) console.error(`\n${problems.length} problem${problems.length === 1 ? "" : "s"} in the Crew's What's new for ${section} (docs/contributing.md, "Changelog")`);
    process.exit(problems.length ? 1 : 0);
  } else if (cmd === "build") {
    const data = buildNews(text, await readCatalog(root), { unreleased: rest.includes("--unreleased") });
    const out = flag("--out");
    const json = `${JSON.stringify(data, null, 1)}\n`;
    // Untouched when nothing changed, so a build watching the file does not run again for nothing.
    if (out) {
      if (!(await Bun.file(out).exists()) || (await Bun.file(out).text()) !== json) await Bun.write(out, json);
    } else process.stdout.write(json);
  } else {
    console.error("usage: bun scripts/crew-news.ts check <version|unreleased> | build [--out file] [--unreleased]");
    process.exit(2);
  }
}
