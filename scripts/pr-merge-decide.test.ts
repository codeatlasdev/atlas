import { describe, expect, test } from "bun:test";
import { type Check, type Facts, decide } from "./pr-merge-decide";

const SHA = "a".repeat(40);
const OLD = "b".repeat(40);
const good: Facts = {
  repo: "codeatlasdev/atlas",
  number: 509,
  title: "fix(desktop): the first click after closing a modal is delivered",
  state: "OPEN",
  isDraft: false,
  headBranch: "fix/modal-click",
  headSha: SHA,
  baseRef: "main",
  behindBy: 0,
  branchTip: SHA,
  runs: [{ headSha: SHA, status: "completed", conclusion: "success", createdAt: "2026-11-16T10:00:00Z", url: "https://x/1" }],
  checks: [],
  required: [],
  linked: ["codeatlasdev/atlas#501", "codeatlasdev/atlas#504"],
  signoff: { name: "Matheus", email: "matheus@codeatlas.com.br" },
  login: "mvilacad",
  maintainer: true,
  proof: "bun run check:changed (/wt, 2026-12-29T00:00:00Z)",
};
const run = (o: Partial<Facts["runs"][number]>) => ({ ...good.runs[0], ...o });
const check = (o: Partial<Check> = {}): Check => ({
  id: 100, name: "Signed-off-by", workflow: "pr.yml", runId: 7, status: "completed", conclusion: "success", url: "https://x/job/100", ...o,
});

describe("decide: refusals, one reason each, every one names its fix", () => {
  const cases: [string, Partial<Facts>, RegExp][] = [
    ["behind main", { behindBy: 3 }, /3 commit\(s\) behind main.*git merge origin\/main/],
    ["head is not the branch tip", { branchTip: OLD }, /not the tip of fix\/modal-click \(bbbbbbbb\)/],
    ["branch deleted", { branchTip: null }, /no longer exists/],
    ["CI pending", { runs: [run({ status: "in_progress", conclusion: null })] }, /is in_progress: wait/],
    ["CI queued", { runs: [run({ status: "queued", conclusion: null })] }, /is queued/],
    ["CI failed", { runs: [run({ conclusion: "failure" })] }, /concluded failure/],
    ["CI cancelled", { runs: [run({ conclusion: "cancelled" })] }, /concluded cancelled/],
    ["no CI run at all", { runs: [] }, /no CI run for head aaaaaaaa/],
    // The statusCheckRollup trap: a green run of the PREVIOUS head must not pass the new one.
    ["green run belongs to an older head", { runs: [run({ headSha: OLD })] }, /no CI run for head aaaaaaaa/],
    ["title not conventional", { title: "Fix the modal click" }, /title is not a conventional commit subject/],
    ["draft", { isDraft: true }, /is a draft.*gh pr ready 509/],
    ["already merged", { state: "MERGED" }, /is MERGED/],
    ["not a maintainer", { maintainer: false, login: "someone" }, /someone is not an active member of atlas-maintainers/],
    ["no git identity", { signoff: null }, /user\.name \/ user\.email are not set/],
    ["placeholder identity", { signoff: { name: "First User", email: "first@example.com" } }, /placeholder/],
    ["--subject not conventional", { subject: "fixed it" }, /--subject is not a conventional/],
  ];
  test.each(cases)("%s", (_name, patch, reason) => {
    const d = decide({ ...good, ...patch });
    expect(d.decision).toBe("refuse");
    expect(d.reasons).toHaveLength(1);
    expect(d.reasons[0]).toMatch(reason);
  });

  test("every problem is listed, not just the first", () => {
    const d = decide({ ...good, behindBy: 1, runs: [], title: "nope", maintainer: false });
    expect(d.reasons).toHaveLength(4);
  });
});

describe("decide: CI is the run of this exact head", () => {
  test("the newest run of the head wins (a rerun after a failure passes)", () => {
    const failed = run({ conclusion: "failure", createdAt: "2026-11-16T09:00:00Z" });
    expect(decide({ ...good, runs: [failed, run({})] }).decision).toBe("merge");
    const newerFailed = run({ conclusion: "failure", createdAt: "2026-11-16T11:00:00Z" });
    expect(decide({ ...good, runs: [run({}), newerFailed] }).decision).toBe("refuse");
  });
  test("a run that left macOS out never counts, however new or green", () => {
    const partial = run({ title: "CI [macOS left out] fix/x", createdAt: "2027-01-01T00:00:00Z" });
    const only = decide({ ...good, runs: [partial] });
    expect(only.decision).toBe("refuse");
    expect(only.reasons).toEqual([expect.stringMatching(/left macOS out.*gh workflow run CI --ref fix\/modal-click/)]);
    const red = run({ conclusion: "failure" });
    expect(decide({ ...good, runs: [red, partial] }).decision).toBe("refuse");
    expect(decide({ ...good, runs: [run({}), partial] }).decision).toBe("merge");
  });
  test("runs of other commits are ignored even when newer", () => {
    expect(decide({ ...good, runs: [run({}), run({ headSha: OLD, conclusion: "failure", createdAt: "2027-01-01T00:00:00Z" })] }).decision).toBe("merge");
  });
});

// Issue #1024: every check of the exact head counts, not only ci.yml. `mergeable` is deliberately not read: a
// CONFLICTING pull request is always behind its base, which `behindBy` already refuses with `git merge origin/<base>`.
describe("decide: every check of the head, not only ci.yml (#1024)", () => {
  const refused: [string, Partial<Facts>, RegExp][] = [
    // #1389 was merged while its `Pull request` run (Conventional title, Signed-off-by) was still running.
    ["a pending pr.yml check", { checks: [check({ status: "in_progress", conclusion: null })] }, /Signed-off-by \(pr\.yml\) is in_progress: wait for it to finish, then rerun .*https:\/\/x\/job\/100/],
    ["a queued check", { checks: [check({ status: "queued", conclusion: null })] }, /is queued: wait/],
    ["a failed path-filtered workflow", { checks: [check({ name: "Scenarios A to H", workflow: "crew-e2e.yml", conclusion: "failure" })] }, /Scenarios A to H \(crew-e2e\.yml\) concluded failure: fix it and push \(`gh run view --log-failed 7`; https:\/\/x\/job\/100\)/],
    ["a timed out check", { checks: [check({ conclusion: "timed_out" })] }, /concluded timed_out/],
    ["a check that needs approval", { checks: [check({ conclusion: "action_required" })] }, /concluded action_required.*approve/],
    ["a cancelled check nothing replaced", { checks: [check({ conclusion: "cancelled" })] }, /was cancelled and nothing replaced it: `gh run rerun 7 --failed`, then rerun this/],
    ["a cancelled check whose rerun is still running", { checks: [check({ id: 100, conclusion: "cancelled" }), check({ id: 101, status: "in_progress", conclusion: null })] }, /is in_progress/],
    ["a green run superseded by a newer red one", { checks: [check({ id: 100 }), check({ id: 101, conclusion: "failure" })] }, /concluded failure/],
    ["a failing commit status", { checks: [check({ name: "ci/legacy", workflow: undefined, runId: undefined, conclusion: "failure" })] }, /ci\/legacy concluded failure: fix it and push \(https:\/\/x\/job\/100\)/],
    ["a required check that never ran", { required: ["Signed-off-by"], checks: [] }, /required check Signed-off-by has not run on aaaaaaaa: wait for it to start, then rerun/],
    ["a required check that ran only on another workflow's name", { required: ["Conventional title"], checks: [check()] }, /Conventional title has not run on aaaaaaaa/],
  ];
  test.each(refused)("refuses: %s", (_name, patch, reason) => {
    const d = decide({ ...good, ...patch });
    expect(d.decision).toBe("refuse");
    expect(d.reasons).toHaveLength(1);
    expect(d.reasons[0]).toMatch(reason);
  });

  test.each<[string, Partial<Facts>]>([
    ["all green", { required: ["Signed-off-by", "Conventional title"], checks: [check(), check({ id: 101, name: "Conventional title" }), check({ id: 102, name: "Scenarios A to H", workflow: "crew-e2e.yml" })] }],
    // pr.yml has cancel-in-progress: a title edit cancels the running check and starts a new one with the same name.
    ["cancelled by a newer run that went green", { checks: [check({ id: 100, runId: 7, conclusion: "cancelled" }), check({ id: 101, runId: 8 })] }],
    ["failed once, the rerun went green", { checks: [check({ id: 100, conclusion: "failure" }), check({ id: 101 })] }],
    ["skipped", { checks: [check({ conclusion: "skipped" })] }],
    ["neutral", { checks: [check({ conclusion: "neutral" })] }],
    ["a required check that was skipped (it ran)", { required: ["Signed-off-by"], checks: [check({ conclusion: "skipped" })] }],
    ["a required check reported as a commit status", { required: ["ci/legacy"], checks: [check({ name: "ci/legacy", workflow: undefined, runId: undefined })] }],
  ])("merges: %s", (_name, patch) => {
    expect(decide({ ...good, ...patch }).decision).toBe("merge");
  });

  test("the same job name in two workflows is two checks", () => {
    const d = decide({ ...good, checks: [check({ id: 100, name: "Plan", workflow: "ci2.yml", conclusion: "cancelled" }), check({ id: 101, name: "Plan", workflow: "other.yml" })] });
    expect(d.reasons).toHaveLength(1);
    expect(d.reasons[0]).toMatch(/Plan \(ci2\.yml\) was cancelled/);
  });

  test("a ci.yml job is judged by the ci.yml run (infra reruns, #520), once, not again as a check", () => {
    const d = decide({
      ...good,
      runs: [run({ id: 99, attempt: 1, infra: ["lost"], conclusion: "failure" })],
      checks: [check({ name: "Rust (Windows, full workspace)", workflow: "ci.yml", conclusion: "failure" }), check({ id: 101, name: "CI", workflow: "ci.yml", conclusion: "failure" })],
      required: ["CI"],
    });
    expect(d.reasons).toHaveLength(1);
    expect(d.reasons[0]).toMatch(/only by infrastructure/);
  });

  test("every red check is listed", () => {
    const d = decide({ ...good, checks: [check({ conclusion: "failure" }), check({ id: 101, name: "Conventional title", status: "queued", conclusion: null })] });
    expect(d.reasons).toHaveLength(2);
  });
});

describe("decide: a red CI run that only ended by infrastructure (issue #520)", () => {
  test.each<[string, Partial<Facts["runs"][number]>, RegExp]>([
    ["attempt 1: the rerun is pending", { id: 99, attempt: 1, infra: ["lost"], conclusion: "failure" }, /runner lost, rerun pending \(attempt 1 of 3.*wait for the new attempt/],
    ["attempt 2: still pending", { id: 99, attempt: 2, infra: ["lost"], conclusion: "failure" }, /runner lost, rerun pending \(attempt 2 of 3/],
    ["attempt 3: no rerun is pending, say what to do", { id: 99, attempt: 3, infra: ["lost"], conclusion: "failure" }, /on every attempt \(3 of 3\): no rerun is pending; `gh run rerun --failed 99`/],
    ["no runner was available", { id: 99, attempt: 1, infra: ["unavailable"], conclusion: "failure" }, /no runner was available, rerun pending \(attempt 1 of 3/],
    ["no runner was available, attempt 3", { id: 99, attempt: 3, infra: ["unavailable"], conclusion: "failure" }, /\(no runner was available\), on every attempt \(3 of 3\)/],
    ["both kinds", { id: 99, attempt: 1, infra: ["lost", "unavailable"], conclusion: "failure" }, /runner lost and no runner was available, rerun pending/],
    ["a real failure keeps the plain text", { id: 99, attempt: 1, infra: null, conclusion: "failure" }, /concluded failure: fix it and push/],
    ["no infra fact (not looked at) keeps the plain text", { conclusion: "failure" }, /concluded failure: fix it and push/],
  ])("%s", (_n, patch, reason) => {
    const d = decide({ ...good, runs: [run(patch)] });
    expect(d.decision).toBe("refuse");
    expect(d.reasons).toHaveLength(1);
    expect(d.reasons[0]).toMatch(reason);
  });
});

describe("decide: subject and body", () => {
  test("all green: merge, subject '<title> (#N)', body is Closes lines from the linked issues plus the sign-off", () => {
    const d = decide(good);
    expect(d.decision).toBe("merge");
    expect(d.reasons).toEqual([]);
    expect(d.subject).toBe(`${good.title} (#509)`);
    expect(d.body).toBe("Closes #501\nCloses #504\n\nSigned-off-by: Matheus <matheus@codeatlas.com.br>");
  });
  test("no linked issues: the body is only the sign-off", () => {
    expect(decide({ ...good, linked: [] }).body).toBe("Signed-off-by: Matheus <matheus@codeatlas.com.br>");
  });
  test("a title that already ends in (#N) is not suffixed twice; --subject overrides the title", () => {
    expect(decide({ ...good, title: "fix: x (#509)" }).subject).toBe("fix: x (#509)");
    expect(decide({ ...good, subject: "fix(desktop): shorter" }).subject).toBe("fix(desktop): shorter (#509)");
  });
  test("a refused decision never carries a placeholder sign-off", () => {
    const d = decide({ ...good, signoff: { name: "Your Name", email: "you@MacBook.local" } });
    expect(d.body).not.toContain("Signed-off-by");
  });
});

// CI is off while Atlas is in alpha: its green runs tested nothing, so the gate is the proof on this machine.
describe("the local proof", () => {
  test("a green head without one is refused, naming the command; with one it merges", () => {
    const off = [run({ title: "CI [off, nothing tested] 509/merge" })];
    expect(decide({ ...good, runs: off, proof: null }).reasons.join()).toContain("`bun run check:changed`");
    expect(decide({ ...good, runs: off }).decision).toBe("merge");
  });

  test("a newer run that was off does not hide a dispatched one that failed", () => {
    const runs = [
      run({ conclusion: "failure", createdAt: "2026-11-16T09:00:00Z" }),
      run({ title: "CI [off, nothing tested] 509/merge", createdAt: "2026-11-16T10:00:00Z" }),
    ];
    expect(decide({ ...good, runs }).decision).toBe("refuse");
  });
});
