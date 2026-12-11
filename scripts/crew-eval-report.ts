// The scenario suite of Atlas Crew (R11, #708) as the scheduled workflow reports it: `atlas crew eval --json` gives the
// score of each RFC acceptance scenario A to H and the bullets that regressed below the committed baseline. This turns it
// into the table of the job's summary and, on the scheduled run, into the one open issue.
//   bun scripts/crew-eval-report.ts <eval.json>                    print the markdown table
//   bun scripts/crew-eval-report.ts <eval.json> --sync-issue       the same, then keep ONE open issue labelled `area: crew` in
//                                                                  step with it: created when a bullet regressed, edited in
//                                                                  place, closed when none did (needs gh and GH_TOKEN with
//                                                                  `issues: write`)
import { readFileSync } from "node:fs";
import { ghOut } from "./gh";

/** First line of the issue body: how the workflow finds its own issue among the others labelled `area: crew`. */
export const MARKER = "<!-- crew-eval -->";
export const TITLE = "Crew scenario suite: a scenario regressed";
const LABEL = "area: crew";

export type Bullet = { id: string; text: string; result: string; detail?: string };
export type Scenario = { id: string; title: string; pass: number; total: number; bullets: Bullet[] };
export type Eval = { pass: number; total: number; scenarios: Scenario[]; regressions: string[]; improvements: string[] };

/** Per scenario: its score and the bullets that wait for a roadmap item, each with the item. */
export function table(e: Eval): string {
  const rows = e.scenarios.map((s) => {
    const waiting = s.bullets.filter((b) => b.result.startsWith("pending(")).map((b) => `${b.id} ${b.result.slice("pending".length)}`);
    const failed = s.bullets.filter((b) => b.result === "fail").map((b) => b.id);
    return `| ${s.id} ${s.title} | ${s.pass}/${s.total} | ${[...waiting, ...failed.map((f) => `**FAIL ${f}**`)].join(" ")} |`;
  });
  return ["| Scenario | Score | Waiting on |", "|---|---|---|", ...rows, `| **All** | **${e.pass}/${e.total}** | |`].join("\n");
}

/** The issue body, or null when nothing regressed. The same result gives the same text, so an unchanged issue is not edited. */
export function issueBody(e: Eval): string | null {
  if (e.regressions.length === 0) return null;
  return [
    MARKER,
    "A bullet of the RFC's acceptance scenarios (section 29) failed, or one that passed before no longer does.",
    "",
    table(e),
    "",
    "Regressed:",
    ...e.regressions.map((r) => `- ${r}`),
    "",
    "This issue is kept by the `Crew eval` workflow (`scripts/crew-eval-report.ts`): it edits this list on every scheduled run and closes the issue when nothing regressed.",
  ].join("\n");
}

type Gh = (...args: string[]) => Promise<string>;

/** Brings the one open issue of the workflow in step with `e`: create, edit in place, or close; never a second one. */
export async function sync(e: Eval, gh: Gh = ghOut): Promise<void> {
  const open: { number: number; body: string }[] = JSON.parse(await gh("issue", "list", "--state", "open", "--label", LABEL, "--limit", "100", "--json", "number,body"));
  const mine = open.filter((i) => i.body.includes(MARKER)).sort((a, b) => a.number - b.number);
  const body = issueBody(e);
  if (body === null) {
    for (const i of mine) await gh("issue", "close", String(i.number), "--comment", "No scenario regressed on the latest run.");
    return;
  }
  if (mine.length === 0) {
    await gh("issue", "create", "--title", TITLE, "--label", LABEL, "--body", body);
    return;
  }
  const [keep, ...dupes] = mine;
  if (keep.body !== body) await gh("issue", "edit", String(keep.number), "--body", body);
  for (const i of dupes) await gh("issue", "close", String(i.number), "--comment", `Duplicate of #${keep.number}.`);
}

if (import.meta.main) {
  const path = process.argv[2];
  if (!path) throw new Error("usage: bun scripts/crew-eval-report.ts <eval.json> [--sync-issue]");
  const e: Eval = JSON.parse(readFileSync(path, "utf8"));
  console.log(table(e));
  if (e.improvements.length) console.log(`\nImproved (update baseline.json):\n${e.improvements.map((i) => `- ${i}`).join("\n")}`);
  if (e.regressions.length) console.log(`\nRegressed:\n${e.regressions.map((i) => `- ${i}`).join("\n")}`);
  if (process.argv.includes("--sync-issue")) await sync(e);
}
