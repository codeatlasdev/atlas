// .github/labels.yml is what GitHub will be given, and the dry run prints it as commands a person pastes into a shell:
// both the file and every rule that protects them are checked here.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { parseLabels } from "./sync-labels";

const file = join(import.meta.dir, "..", ".github", "labels.yml");

test(".github/labels.yml is valid, and the dry run prints one forced create per label", () => {
  const { labels, errors } = parseLabels(readFileSync(file, "utf8"));
  expect(errors).toEqual([]);
  const p = Bun.spawnSync([process.execPath, join(import.meta.dir, "sync-labels.ts"), "--dry-run"]);
  expect(p.exitCode).toBe(0);
  const lines = p.stdout.toString().trim().split("\n");
  expect(lines).toHaveLength(labels.length);
  for (const line of lines) expect(line).toMatch(/^gh label create .* --force$/);
});

describe("a labels file GitHub or a shell could not take is refused", () => {
  const ok = 'color: "d73a4a"\n  description: d';
  test.each([
    ["not a list", "a: 1", "non-empty list"],
    ["invalid YAML", "- name: [", "invalid YAML"],
    ["no name", `- ${ok}`, "missing name"],
    ["long name", `- name: ${"n".repeat(51)}\n  ${ok}`, "max 50"],
    ["duplicate by case", `- name: A\n  ${ok}\n- name: a\n  ${ok}`, "duplicate of #1"],
    ["short color", '- name: a\n  color: "d73"\n  description: d', "not 6 hex digits"],
    ["a color YAML reads as a number", "- name: a\n  color: 123456\n  description: d", "not 6 hex digits"],
    ["no description", '- name: a\n  color: "d73a4a"', "missing description"],
    ["long description", `- name: a\n  color: "d73a4a"\n  description: ${"d".repeat(101)}`, "max 100"],
    ["a shell expansion", '- name: a\n  color: "d73a4a"\n  description: $(x)', "double-quoted"],
    ["a tab", '- name: "a\\tb"\n  ' + ok, "tab or newline"],
    ["unknown key", `- name: a\n  ${ok}\n  extra: 1`, "unknown keys extra"],
  ])("%s", (_case, yaml, message) => {
    expect(parseLabels(yaml).errors.join("\n")).toContain(message);
  });
});
