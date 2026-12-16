// The scheduled scenario suite's report (scripts/crew-eval-report.ts): the per-scenario table and the one issue that
// says a scenario regressed. The input is the shape `atlas crew eval --json` prints.
import { describe, expect, test } from "bun:test";
import { MARKER, TITLE, issueBody, sync, table, type Eval } from "./crew-eval-report";

const bullet = (id: string, result: string) => ({ id, text: id, result });
const green: Eval = {
  pass: 3,
  total: 5,
  scenarios: [
    { id: "A", title: "Configure an organization", pass: 1, total: 2, bullets: [bullet("A1", "pending(R6)"), bullet("A5", "pass")] },
    { id: "G", title: "Organizational memory", pass: 2, total: 3, bullets: [bullet("G1", "pass"), bullet("G2", "pass"), bullet("G3", "pending(R3)")] },
  ],
  regressions: [],
  improvements: [],
};
const red: Eval = { ...green, regressions: ["A5 Simulation is available: was pass, now fail"] };

type Call = string[];
const fakeGh = (open: { number: number; body: string }[]) => {
  const calls: Call[] = [];
  const gh = async (...args: string[]) => {
    calls.push(args);
    return args[0] === "issue" && args[1] === "list" ? JSON.stringify(open) : "";
  };
  return { gh, calls };
};

describe("table", () => {
  test("scores each scenario and names the item a pending bullet waits for", () => {
    const t = table(green);
    expect(t).toContain("| A Configure an organization | 1/2 | A1 (R6) |");
    expect(t).toContain("| G Organizational memory | 2/3 | G3 (R3) |");
    expect(t).toContain("| **All** | **3/5** | |");
  });

  test("a failing bullet stands out in its scenario", () => {
    const e: Eval = { ...green, scenarios: [{ ...green.scenarios[0], bullets: [bullet("A5", "fail")] }, green.scenarios[1]] };
    expect(table(e)).toContain("**FAIL A5**");
  });
});

describe("the one issue", () => {
  test("nothing regressed: no body, and an open issue of ours is closed", async () => {
    expect(issueBody(green)).toBeNull();
    const { gh, calls } = fakeGh([{ number: 7, body: `${MARKER}\nold` }]);
    await sync(green, gh);
    expect(calls.map((c) => c.slice(0, 3))).toEqual([["issue", "list", "--state"], ["issue", "close", "7"]]);
  });

  test("a regression creates the issue once, then edits it in place and never opens a second", async () => {
    const created = fakeGh([]);
    await sync(red, created.gh);
    const create = created.calls.find((c) => c[1] === "create")!;
    expect(create).toContain(TITLE);
    expect(create[create.indexOf("--body") + 1]).toContain("A5 Simulation is available");

    const same = fakeGh([{ number: 9, body: issueBody(red)! }]);
    await sync(red, same.gh);
    expect(same.calls.map((c) => c[1])).toEqual(["list"]);

    const changed = fakeGh([{ number: 9, body: `${MARKER}\nstale` }]);
    await sync(red, changed.gh);
    expect(changed.calls.map((c) => c.slice(1, 3))).toEqual([["list", "--state"], ["edit", "9"]]);
  });

  test("an issue that is not ours is left alone, and a duplicate of ours is closed", async () => {
    const { gh, calls } = fakeGh([
      { number: 3, body: "someone else's" },
      { number: 5, body: `${MARKER}\nours` },
      { number: 6, body: `${MARKER}\nours again` },
    ]);
    await sync(red, gh);
    expect(calls.filter((c) => c[1] !== "list").map((c) => [c[1], c[2]])).toEqual([["edit", "5"], ["close", "6"]]);
  });
});
