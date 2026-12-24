// sync-labels.ts: make the repository's labels match .github/labels.yml, from your machine
// (no Actions minutes). Idempotent: `gh label create --force` creates a missing label and
// updates the color and description of an existing one. It never deletes anything.
//
// Usage: bun scripts/sync-labels.ts [--dry-run] [--prune] [--repo OWNER/REPO] [--file PATH]
//   --dry-run  print the `gh label create` commands, run nothing, need no login
//   --prune    after syncing, LIST labels on the repo that are not in the file (never deletes)
//   --repo     default: codeatlasdev/atlas
//   --file     default: .github/labels.yml
import { existsSync, readFileSync } from "node:fs";
import { basename, resolve } from "node:path";
import { ghCommand, ghOut } from "./gh";

export type Label = { name: string; color: string; description: string };

/** The labels of a labels file, or every reason GitHub or the dry run could not take them. */
export function parseLabels(text: string): { labels: Label[]; errors: string[] } {
  let data: unknown;
  try {
    data = Bun.YAML.parse(text);
  } catch (e) {
    return { labels: [], errors: [`invalid YAML: ${e instanceof Error ? e.message : String(e)}`] };
  }
  if (!Array.isArray(data) || data.length === 0) return { labels: [], errors: ["expected a non-empty list of labels"] };
  const errors: string[] = [];
  const seen = new Map<string, number>(); // GitHub treats names that differ in case as one label
  data.forEach((label, i) => {
    const at = i + 1;
    if (typeof label !== "object" || label === null || Array.isArray(label)) return errors.push(`#${at}: not a mapping`);
    const { name, color, description, ...extra } = label as Record<string, unknown>;
    if (typeof name !== "string" || !name.trim()) return errors.push(`#${at}: missing name`);
    const quoted = JSON.stringify(name);
    if (name.length > 50) errors.push(`${quoted}: name is ${name.length} chars (max 50)`);
    const first = seen.get(name.toLowerCase());
    if (first) errors.push(`${quoted}: duplicate of #${first}`);
    seen.set(name.toLowerCase(), at);
    if (typeof color !== "string" || !/^[0-9a-fA-F]{6}$/.test(color))
      errors.push(`${quoted}: color ${JSON.stringify(color)} is not 6 hex digits (quote it: YAML reads 123456 as a number)`);
    if (typeof description !== "string" || !description.trim()) errors.push(`${quoted}: missing description`);
    else if (description.length > 100) errors.push(`${quoted}: description is ${description.length} chars (max 100)`);
    for (const [key, value] of [["name", name], ["description", description]] as const) {
      if (typeof value !== "string") continue;
      if (/["$`\\]/.test(value)) errors.push(`${quoted}: ${key} contains a double quote, $, backtick or backslash (the dry run prints it double-quoted)`);
      if (/[\t\n]/.test(value)) errors.push(`${quoted}: ${key} contains a tab or newline`);
    }
    if (Object.keys(extra).length) errors.push(`${quoted}: unknown keys ${Object.keys(extra).sort().join(", ")}`);
  });
  return { labels: errors.length ? [] : (data as Label[]), errors };
}

function usage(message: string): never {
  console.error(message);
  process.exit(2);
}

async function main(args: string[]) {
  let repo = "codeatlasdev/atlas";
  let file = resolve(import.meta.dir, "..", ".github", "labels.yml");
  let dry = false;
  let prune = false;
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (a === "--dry-run") dry = true;
    else if (a === "--prune") prune = true;
    else if (a === "--repo") repo = args[++i] ?? usage("--repo needs OWNER/REPO");
    else if (a === "--file") file = args[++i] ?? usage("--file needs a path");
    else if (a === "-h" || a === "--help") return console.log("usage: bun scripts/sync-labels.ts [--dry-run] [--prune] [--repo OWNER/REPO] [--file PATH]");
    else usage(`unknown argument: ${a}`);
  }
  if (!existsSync(file)) usage(`labels file not found: ${file}`);
  if (!dry && !Bun.which(ghCommand()[0]!)) usage("gh is required (https://cli.github.com)");
  const { labels, errors } = parseLabels(readFileSync(file, "utf8"));
  if (errors.length) usage(errors.map((e) => `${file}: ${e}`).join("\n"));

  for (const { name, color, description } of labels) {
    // Shown double-quoted for readability; `parseLabels` refuses what would break out of the quotes.
    if (dry) console.log(`gh label create --repo ${repo} "${name}" --color ${color} --description "${description}" --force`);
    else await ghOut("label", "create", "--repo", repo, name, "--color", color, "--description", description, "--force");
  }

  if (prune && dry) console.error(`# --prune (dry run): would list labels of ${repo} that are not in ${file}`);
  else if (prune) {
    console.log(`Labels on ${repo} that are not in ${basename(file)} (not deleted):`);
    const known = new Set(labels.map((l) => l.name));
    const remote = await ghOut("label", "list", "--repo", repo, "--limit", "500", "--json", "name", "--jq", ".[].name");
    for (const name of remote.split("\n").filter((n) => n && !known.has(n)).sort()) console.log(`  ${name}`);
  }
  console.error(`${dry ? "dry run: " : ""}${labels.length} labels from ${basename(file)}`);
}

if (import.meta.main) await main(process.argv.slice(2));
