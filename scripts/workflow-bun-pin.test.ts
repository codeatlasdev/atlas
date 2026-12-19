// Bun is pinned in ONE place, `.bun-version`: the startup bundle's gzip size (and so apps/desktop/bundle-budget.json)
// moves with the zlib of the Bun that runs the build, and an unpinned `oven-sh/setup-bun` downloads whatever is latest
// (1.4.5 -> 1.5.0 moved it by ~14 KiB and failed the ratchet of every open PR). Every setup-bun step must read the file.
import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const root = join(import.meta.dir, "..");

type Step = { uses?: string; with?: Record<string, unknown> };
type Doc = { jobs?: Record<string, { steps?: Step[] }>; runs?: { steps?: Step[] } };

/** The setup-bun steps of one workflow or composite action that do not read `.bun-version`. */
function unpinned(yaml: string): string[] {
  const doc = Bun.YAML.parse(yaml) as Doc;
  const steps = [...Object.values(doc.jobs ?? {}).flatMap((j) => j.steps ?? []), ...(doc.runs?.steps ?? [])];
  return steps
    .filter((s) => s.uses?.startsWith("oven-sh/setup-bun@"))
    .filter((s) => s.with?.["bun-version-file"] !== ".bun-version" || s.with?.["bun-version"] !== undefined)
    .map((s) => s.uses!);
}

function ymlFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? ymlFiles(join(dir, e.name)) : /\.ya?ml$/.test(e.name) ? [join(dir, e.name)] : [],
  );
}

describe("Bun is pinned by .bun-version", () => {
  test("the file is one plain version", () => {
    expect(readFileSync(join(root, ".bun-version"), "utf8")).toMatch(/^\d+\.\d+\.\d+\n$/);
  });

  test("every setup-bun step in .github reads it (and none sets bun-version next to it)", () => {
    const files = ymlFiles(join(root, ".github"));
    const bad = files.flatMap((f) => unpinned(readFileSync(f, "utf8")).map((u) => `${relative(root, f)}: ${u}`));
    expect(bad).toEqual([]);
    // The walk must find the steps, or the test above passes on an empty list.
    expect(files.filter((f) => readFileSync(f, "utf8").includes("oven-sh/setup-bun@")).length).toBeGreaterThan(5);
  });

  test("a step without bun-version-file, or with a literal bun-version, is reported", () => {
    const wf = (withBlock: string) => `jobs:\n  a:\n    steps:\n      - uses: oven-sh/setup-bun@abc # v2\n${withBlock}      - run: echo\n`;
    expect(unpinned(wf("        with:\n          no-cache: true\n"))).toHaveLength(1);
    expect(unpinned(wf(""))).toHaveLength(1);
    expect(unpinned(wf("        with:\n          bun-version: latest\n          bun-version-file: .bun-version\n"))).toHaveLength(1);
    expect(unpinned(wf("        with:\n          bun-version-file: .bun-version\n"))).toEqual([]);
    const composite = "runs:\n  using: composite\n  steps:\n    - uses: oven-sh/setup-bun@abc\n";
    expect(unpinned(composite)).toHaveLength(1);
  });
});
