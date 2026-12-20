// "What's new in the Crew": the Crew headlines of CHANGELOG.md with a plain "try this" line each, collected into the page
// the desktop app ships and the site publishes (#1224).
//
// An entry of CHANGELOG.md that is about the crew (`<!-- areas: crew, ... -->`, see changelog-areas.ts) carries its try-this
// on a second, indented line, or says it is internal:
//
//   - **Crew: invite a person with a link.** The owner invites ... <!-- areas: crew, desktop -->
//     Try: Open the settings of a crew server, choose People and press Invite. <!-- show: server-people -->
//
//   - **Crew: audit lines name the task.** ... <!-- areas: crew -->
//     <!-- internal -->
//
// `Try:` is one sentence, an action the person can do in the app. `<!-- show: <id> -->` ends it when a screen exists that
// the app can open for it (the **Show me** button; `SHOW` lists the ids and where each exists). `<!-- internal -->` says the
// line is not something a person can try (a protocol field, a refactor); it is the only way a headline goes without a Try.
//
// What is enforced where:
//  - always (changelog-lint.ts, every PR): the syntax above, and that a Try line sits on an entry about the crew;
//  - at release (`bun scripts/crew-news.ts check <version>`, from release.sh and the release workflow): every Added and
//    Changed entry of that version about the crew has a Try line or `internal`, the failing line's text in the message;
//  - always (a scripts test): the words of every Try line and headline exist in the i18n catalog (`i18n/messages/crew_news`)
//    with the same English, so `bun run i18n:check` is what holds the pt-BR translation of each line.
//
// The page is data built from the CHANGELOG and that catalog: `buildNews` gives `{ releases: [{ version, date, entries }] }`
// with both languages of every line, which the app bundles (offline) and the site renders.

import { readAreas } from "./changelog-areas.ts";

export type Problem = { line: number; message: string };

/**
 * The screens a **Show me** button can open, and where each exists. Atlas Desktop (`apps/desktop/src/lib/crew/newsShow.ts`
 * holds the same ids and opens them; a test keeps both equal) and Atlas Mobile read the platforms: a button for a screen the
 * platform does not have is not drawn.
 */
export const SHOW = {
  /** Add a crew server, on its "Join with a code or link" way in. */
  "join-server": ["desktop"],
  /** A crew server's People page. */
  "server-people": ["desktop", "mobile"],
  /** A crew server's settings page, on Overview. */
  "server-settings": ["desktop"],
} as const satisfies Record<string, readonly ("desktop" | "mobile")[]>;

export type ShowId = keyof typeof SHOW;

export interface NewsEntry {
  /** Line of the entry in the file (1-based). */
  line: number;
  /** The `## [x]` heading's name, "Unreleased" or a version. */
  section: string;
  /** The `###` heading it sits under, lowercased ("added", "changed", "fixed"...). */
  kind: string;
  /** The entry's first line, as written, for messages. */
  first: string;
  /** The bold lead, plain text, "Crew: " dropped and its closing period removed: what the page calls the headline. */
  headline: string;
  /** Catalog key stem of the headline: `crew_news_<id>_title` and `crew_news_<id>_try`. */
  id: string;
  /** The Try sentence (markdown, the show marker removed), or null. */
  tryText: string | null;
  /** The screen **Show me** opens, or null. */
  show: string | null;
  internal: boolean;
  about: boolean;
}

const TRY = /^\s+Try:\s*(.*)$/;
const INTERNAL = /^\s+<!--\s*internal\s*-->\s*$/;
const SHOW_MARKER = /[ \t]*<!--\s*show:\s*([^>]*?)\s*-->\s*$/;
const TRY_MAX = 240;

/** Markdown of a headline as plain words: bold, code, links, a trailing `(#123)` or `(`code`)` reference and a leading "Crew:", "Desktop:" or "Mobile:" removed (the page is the Crew's already). */
export function plainHeadline(raw: string): string {
  let s = raw
    .replace(/\s*\((?:`[^`]*`|\[?#\d+\]?(?:\([^)]*\))?)\)/g, "")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/[`*_]/g, "")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/[.:]$/, "")
    .replace(/^(?:Atlas\s+)?(?:Crew|Desktop|Mobile):\s+/, "");
  if (s) s = s[0]!.toUpperCase() + s.slice(1);
  return s;
}

/** `invite_a_person_with_a_link`: the catalog key stem of a headline (at most 48 characters, cut at a word). */
export function idOf(headline: string): string {
  const words = headline
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .split(/[^a-z0-9]+/)
    .filter(Boolean);
  let id = "";
  for (const w of words) {
    if (id && id.length + 1 + w.length > 48) break;
    id = id ? `${id}_${w}` : w;
  }
  return id;
}

/** Every entry of CHANGELOG.md (a top-level bullet under a `###` heading of a `## [x]` section), with what it says about the crew's news. */
export function parseNews(text: string): NewsEntry[] {
  const out: NewsEntry[] = [];
  let section = "";
  let kind = "";
  let cur: NewsEntry | null = null;
  text.split("\n").forEach((line, i) => {
    const n = i + 1;
    if (line.startsWith("## ")) {
      section = line.slice(3).trim().replace(/^\[([^\]]*)\].*$/, "$1");
      kind = "";
      cur = null;
      return;
    }
    if (line.startsWith("### ")) {
      kind = line.slice(4).trim().toLowerCase();
      cur = null;
      return;
    }
    if (!section || !kind) return;
    if (/^- /.test(line)) {
      const body = line.slice(2);
      const lead = /^\*\*(.+?)\*\*/.exec(body)?.[1] ?? /^(.+?)(?:\. |\.$)/.exec(body)?.[1] ?? body;
      const headline = plainHeadline(lead);
      cur = {
        line: n,
        section,
        kind,
        first: line,
        headline,
        id: idOf(headline),
        tryText: null,
        show: null,
        internal: false,
        about: readAreas(line)?.areas.includes("crew") ?? false,
      };
      out.push(cur);
      return;
    }
    if (!cur) return;
    if (INTERNAL.test(line)) {
      cur.internal = true;
      return;
    }
    const t = TRY.exec(line);
    if (t) {
      let sentence = t[1]!;
      const show = SHOW_MARKER.exec(sentence);
      if (show) {
        cur.show = show[1]!;
        sentence = sentence.replace(SHOW_MARKER, "");
      }
      cur.tryText = sentence.trim();
    }
  });
  return out;
}

const WHERE = "a second, indented line `  Try: <one sentence the person can do in the app>` (end it with `<!-- show: id -->` for a Show me button), or `  <!-- internal -->` when there is nothing to try";

const entryText = (e: NewsEntry) => `${e.section}: "${e.first.slice(0, 80)}"`;

/**
 * The problems of the Try lines in `text`. Syntax is judged everywhere; `requireTry` names the one section (a version, or
 * "Unreleased") in which every Added and Changed entry about the crew must have a Try line or be internal.
 */
export function newsProblems(text: string, requireTry: string | null = null): Problem[] {
  const problems: Problem[] = [];
  const seen = new Map<string, number>();
  for (const e of parseNews(text)) {
    const bad = (why: string) => problems.push({ line: e.line, message: `${entryText(e)}: ${why}` });
    if (e.tryText !== null) {
      if (e.tryText === "") bad("`Try:` has no text");
      else if (e.tryText.length > TRY_MAX) bad(`the Try line is ${e.tryText.length} characters: one short sentence, at most ${TRY_MAX}`);
      if (!e.about) bad("has a Try line but is not about the crew (its areas marker names no `crew`): the page would never show it");
      if (e.internal) bad("is `internal` and has a Try line: say one or the other");
      if (e.show !== null && !(e.show in SHOW)) bad(`unknown show id "${e.show}" (use one of ${Object.keys(SHOW).join(", ")})`);
      if (e.id === "") bad("its headline has no words to key the translation by");
      const key = `${e.section}|${e.id}`;
      const first = seen.get(key);
      if (first !== undefined) bad(`another entry of this section has the same headline (line ${first}): the translation keys would collide`);
      else seen.set(key, e.line);
    } else if (e.show !== null) {
      bad("`show` belongs on a Try line");
    }
    if (requireTry !== null && e.section === requireTry && e.about && !e.internal && e.tryText === null && (e.kind === "added" || e.kind === "changed")) {
      bad(`a Crew headline has no Try line: add ${WHERE}`);
    }
  }
  return problems;
}

/** The English words of the crew_news catalog, key to text. */
export type Catalog = Record<string, string>;

export const titleKey = (id: string) => `crew_news_${id}_title`;
export const tryKey = (id: string) => `crew_news_${id}_try`;

/** The entries that carry a Try line and about the crew, in the section named (or every one with `section` null). */
export const withTry = (entries: NewsEntry[], section: string | null = null): NewsEntry[] =>
  entries.filter((e) => e.about && e.tryText && (section === null || e.section === section));

/**
 * What is missing or different in the catalog for the entries with a Try line: each headline and Try sentence is a message
 * of the `crew_news` area with the same English, so `bun run i18n:check` holds the pt-BR of every line.
 */
export function catalogProblems(entries: NewsEntry[], en: Catalog): Problem[] {
  const problems: Problem[] = [];
  const add = (e: NewsEntry, key: string, text: string, label: string) => {
    const have = en[key];
    const stem = `bun run i18n:add ${key} ${JSON.stringify(text)} --desc ${JSON.stringify(`${label} of a Crew headline on the "What's new in the Crew" page`)} --pt-BR "<translation>"`;
    if (have === undefined) problems.push({ line: e.line, message: `${entryText(e)}: no catalog message ${key}: run ${stem}` });
    else if (have !== text) problems.push({ line: e.line, message: `${entryText(e)}: ${key} says ${JSON.stringify(have)} in i18n/messages/crew_news/en.json but the CHANGELOG says ${JSON.stringify(text)}: make them equal and retranslate pt-BR (bun run i18n:fix)` });
  };
  for (const e of withTry(entries)) {
    add(e, titleKey(e.id), e.headline, "Headline");
    add(e, tryKey(e.id), e.tryText!, "Try line");
  }
  return problems;
}

export interface LineText {
  en: string;
  "pt-BR": string;
}
export interface NewsItem {
  id: string;
  title: LineText;
  try: LineText;
  /** The screen Show me opens (a `SHOW` id). */
  show?: string;
}
export interface NewsRelease {
  /** A version, or "unreleased" (only when asked for: a development build shows what the next release will say). */
  version: string;
  date: string;
  entries: NewsItem[];
}
export interface NewsData {
  releases: NewsRelease[];
}

/**
 * The page: every section with at least one crew entry that has a Try line, newest first as the file lists them, at most
 * `limit` versions. A line without a pt-BR message reads in English (`bun run i18n:check` is what refuses that on a PR).
 */
export function buildNews(text: string, catalog: { en: Catalog; "pt-BR": Catalog }, opts: { unreleased?: boolean; limit?: number } = {}): NewsData {
  const dates = new Map<string, string>();
  for (const m of text.matchAll(/^## \[([^\]]+)\](?:\s*[—–-]\s*(\d{4}-\d{2}-\d{2}))?/gm)) dates.set(m[1]!, m[2] ?? "");
  const bySection = new Map<string, NewsItem[]>();
  for (const e of withTry(parseNews(text))) {
    const unreleased = /^unreleased$/i.test(e.section);
    if (unreleased && !opts.unreleased) continue;
    const key = unreleased ? "unreleased" : e.section;
    const pick = (k: string, en: string): LineText => ({ en, "pt-BR": catalog["pt-BR"][k] ?? en });
    const item: NewsItem = { id: e.id, title: pick(titleKey(e.id), e.headline), try: pick(tryKey(e.id), e.tryText!) };
    if (e.show && e.show in SHOW) item.show = e.show;
    bySection.set(key, [...(bySection.get(key) ?? []), item]);
  }
  const releases = [...bySection].map(([version, entries]) => ({ version, date: dates.get(version === "unreleased" ? "Unreleased" : version) ?? "", entries }));
  return { releases: releases.slice(0, opts.limit ?? 12) };
}

// The command line (check, build) and the reading of the catalog files are in crew-news.ts, which needs Bun; this file does not, so
// Atlas Desktop's tests can import it.
