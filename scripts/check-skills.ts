// check-skills.ts: validate every skills/<name>/SKILL.md against the Agent Skills spec
// (https://agentskills.io/specification). Usage: bun scripts/check-skills.ts [skills-dir]
// Exit 0 = all valid, 1 = at least one problem (each printed as "<file>: <problem>").
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";

const ALLOWED = ["name", "description", "license", "compatibility", "metadata", "allowed-tools"];
const root = process.argv[2] ?? resolve(import.meta.dir, "..", "skills");
let fail = 0;
const err = (file: string, problem: string) => {
  console.error(`${file}: ${problem}`);
  fail = 1;
};

const isDir = (path: string) => statSync(path, { throwIfNoEntry: false })?.isDirectory() ?? false;
const entries = isDir(root) ? readdirSync(root).filter((e) => !e.startsWith(".")).sort() : [];
const dirs = entries.filter((e) => isDir(join(root, e)));
if (dirs.length === 0) {
  console.error(`no skills under ${root}`);
  process.exit(1);
}
for (const stray of entries.filter((e) => e.endsWith(".md")))
  err(join(root, stray), "flat skills/*.md are unsupported; use skills/<name>/SKILL.md");

for (const dir of dirs) {
  const file = join(root, dir, "SKILL.md");
  if (!existsSync(file)) {
    err(join(root, dir), "missing SKILL.md");
    continue;
  }
  const lines = readFileSync(file, "utf8").split("\n");
  if (lines[0] !== "---") {
    err(file, "must start with '---'");
    continue;
  }
  const end = lines.indexOf("---", 1);
  if (end < 0) {
    err(file, "unclosed frontmatter");
    continue;
  }
  const front = lines.slice(1, end);
  const field = (key: string) => front.find((l) => l.startsWith(`${key}:`))?.slice(key.length + 1).trimStart() ?? "";
  // Top-level keys (lines starting in column 0) must be spec fields.
  for (const line of front) {
    const key = /^([A-Za-z0-9_-]+):/.exec(line)?.[1];
    if (key && !ALLOWED.includes(key)) err(file, `unsupported frontmatter key '${key}' (use metadata:)`);
  }

  const name = field("name").replace(/["']/g, "");
  const description = field("description");
  if (name !== dir) err(file, `name '${name}' must equal directory '${dir}'`);
  if (!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(name)) err(file, "name must be lowercase letters, digits, single hyphens");
  if (name.length > 64) err(file, "name longer than 64 chars");

  if (!description) err(file, "description missing or empty");
  if (/^[>|]/.test(description)) err(file, "description must be a single line");
  const chars = [...description].length;
  if (chars > 1024) err(file, `description is ${chars} chars (max 1024)`);

  // Relative .md links from SKILL.md must exist.
  for (const line of lines)
    for (const [, link] of line.matchAll(/\]\(([A-Za-z0-9_./-]*\.md)\)/g))
      if (!existsSync(join(root, dir, link!))) err(file, `broken link: ${link}`);

  const count = lines.length - 1; // newlines, as `wc -l` counts
  if (count > 500) err(file, `${count} lines (keep SKILL.md under 500)`);
}

if (!fail) console.log(`skills OK (${dirs.length} checked)`);
process.exit(fail);
