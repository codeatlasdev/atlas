// The areas an entry of CHANGELOG.md can name: `- **Title.** text <!-- areas: crew, desktop -->`, the marker at the
// end of the entry's first line. One list for the lint (`changelog-lint.ts`); Atlas Desktop (`apps/desktop/src/lib/
// updates.ts`, which cannot import from here) and the site (`site/functions/_lib/changelog.ts`) keep a copy that
// `changelog-lint.test.ts` holds equal to this one.

export const AREAS = [
  "crew",
  "desktop",
  "mobile",
  "cli",
  "runtime",
  "terminal",
  "editor",
  "mcp",
  "site",
  "docs",
  "windows",
  "linux",
  "macos",
  "security",
  "contributors",
] as const;

export type Area = (typeof AREAS)[number];

/** The marker anywhere in a line, global so a caller can strip every copy. */
export const MARKER = /[ \t]*<!--\s*areas:([^>]*?)-->/g;

/** The areas a line names (`null` without a marker) and the names that are not areas. */
export function readAreas(line: string): { areas: Area[]; unknown: string[] } | null {
  const found = [...line.matchAll(MARKER)];
  if (found.length === 0) return null;
  const names = found.flatMap((m) => m[1]!.split(",").map((s) => s.trim()).filter(Boolean));
  return {
    areas: names.filter((n): n is Area => (AREAS as readonly string[]).includes(n)),
    unknown: names.filter((n) => !(AREAS as readonly string[]).includes(n)),
  };
}
