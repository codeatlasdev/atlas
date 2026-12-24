// bun scripts/merge-queue-trial.ts [--preflight | --dry-run] [--json] [--out <file>]
// The trial of GitHub's merge queue (issue #1453, decision 1), run by the owner outside an agent session: it enqueues and
// merges pull requests, which agents do not. It writes only to codeatlasdev/merge-queue-trial (assertWrite, checked
// before every write) and reads atlas's ruleset and merge settings to copy them. Each question ends as one row of the
// evidence file (expected, seen, link, pass). A rerun keeps the answered rows and continues with the rest.
// --preflight makes only the reads; --dry-run prints every call without making any. `GH` replaces gh (tests).
// Exit 0: every question passed, 1: one failed or the run stopped, 2: bad usage.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import queuePatch from "../.github/merge-queue.json";
import { ghCommand, run } from "./gh";
import { squashBody } from "./pr-closes";

export const REPO = "codeatlasdev/merge-queue-trial";
const SOURCE = "codeatlasdev/atlas";
const SOURCE_RULESET = 25031985;
const URL_ = `https://github.com/${REPO}.git`;
const TEAM_REPO = `orgs/codeatlasdev/teams/atlas-maintainers/repos/${REPO}`;
const MARKER = "Scratch repository for the merge queue trial of codeatlasdev/atlas";
const DEFAULT_OUT = join(homedir(), "atlas-backups", "dx-2027", "merge-queue-trial.json");

/** Throws unless `argv` (a gh argv, or `git push …`) can only write to the trial repository. `ids`: node ids read from it. */
export function assertWrite(argv: string[], ids: Set<string> = new Set()): void {
  const no = (): never => {
    throw new Error(`refused: this would write outside ${REPO}: ${argv.join(" ")}`);
  };
  if (argv[0] === "git") {
    if (argv[1] !== "push" || argv[2] !== URL_ || argv.length !== 4 || !/^HEAD:refs\/heads\/[\w./-]+$/.test(argv[3])) no();
    return;
  }
  if (argv[0] === "repo") {
    if (argv[1] !== "create" || argv[2] !== REPO) no();
    return;
  }
  if (argv[0] === "api" && argv[1] === "graphql") {
    const used = argv.flatMap((a) => /^id=(.*)$/.exec(a)?.[1] ?? []);
    if (!used.length || used.some((id) => !ids.has(id))) no();
    return;
  }
  if (argv[0] === "api") {
    const path = argv.find((a) => /^(repos|orgs)\//.test(a)) ?? no();
    if (path !== TEAM_REPO && path !== `repos/${REPO}` && !path.startsWith(`repos/${REPO}/`)) no();
    if (path.includes("..")) no();
    return;
  }
  const flags = argv.flatMap((a, i) => (a === "-R" || a === "--repo" ? [argv[i + 1]] : []));
  if (!["pr", "issue", "run"].includes(argv[0]) || flags.length !== 1 || flags[0] !== REPO) no();
  // A URL or `owner/repo#n` argument would name another repository whatever -R says.
  if (argv.slice(2).some((a) => /^https?:\/\//.test(a))) no();
}

export type Row = { id: string; question: string; expected: string; seen: string; link: string; pass: boolean };
type Evidence = { repo: string; rows: Row[]; state: Record<string, string | number> };
type Opts = { input?: string; write?: boolean; dry?: string; soft?: boolean };
/** What the read-only look at both repositories found. */
type Preflight = { source: Ruleset; settings: Record<string, unknown>; input: string; repo: string; signs: boolean };

const CI_YML = `name: CI
on:
  pull_request:
  push:
    branches: [main]
  merge_group:
permissions:
  contents: read
concurrency:
  group: ci-\${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: \${{ github.event_name == 'pull_request' }}
jobs:
  test:
    name: Test
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
      # Two files with the same key are each green alone and red together: a semantic conflict.
      - run: '[ -z "$(cat area/* | grep ^key= | sort | uniq -d)" ]'
      # A lost runner stand-in: fails the first attempt of a queue run.
      - if: github.event_name == 'merge_group' && github.run_attempt == 1
        run: '! grep -rqx lost-runner area'
      - run: sleep 45
  ci:
    name: CI
    needs: [test]
    if: \${{ !cancelled() }}
    runs-on: ubuntu-latest
    steps:
      - env:
          R: \${{ needs.test.result }}
        run: '[ "$R" = success ]'
`;

const REQUIRED = ["CI", "Signed-off-by", "Conventional title"];

class Trial {
  ids = new Set<string>();
  calls: string[] = [];
  dir = "";
  ev: Evidence;
  constructor(
    readonly dry: boolean,
    readonly out: string,
    readonly log: (s: string) => void,
  ) {
    this.ev = !dry && existsSync(out) ? JSON.parse(readFileSync(out, "utf8")) : { repo: REPO, rows: [], state: {} };
  }

  save() {
    if (this.dry) return;
    mkdirSync(dirname(this.out), { recursive: true });
    writeFileSync(this.out, `${JSON.stringify(this.ev, null, 2)}\n`);
  }

  async call(argv: string[], o: Opts = {}): Promise<string> {
    if (o.write) assertWrite(argv, this.ids);
    const isGit = argv[0] === "git";
    this.calls.push(`${o.write ? "write" : isGit ? "local" : "read "} ${isGit ? "" : "gh "}${argv.join(" ")}${o.input ? ` <<< ${o.input}` : ""}`);
    if (this.dry) return o.dry ?? "";
    const cmd = isGit ? ["git", "-C", this.dir, ...argv.slice(1)] : [...ghCommand(), ...argv];
    const p = Bun.spawn(cmd, { stdin: o.input === undefined ? "ignore" : new TextEncoder().encode(o.input), stdout: "pipe", stderr: "pipe" });
    const [out, err, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
    if (code !== 0 && !o.soft) throw new Error(`${cmd.slice(0, 5).join(" ")} failed: ${(err || out).trim()}`);
    return code === 0 ? out.trim() : `ERROR ${(err || out).trim()}`;
  }

  async json<T>(argv: string[], o: Opts = {}): Promise<T> {
    return JSON.parse((await this.call(argv, o)) || "null") as T;
  }

  api(method: string, path: string, body?: object): Promise<string> {
    return this.call(["api", "-X", method, path, ...(body ? ["--input", "-"] : [])], {
      write: true,
      input: body && JSON.stringify(body),
      dry: "{}",
    });
  }

  async wait<T>(what: string, probe: () => Promise<T | null>, minutes = 10): Promise<T> {
    if (this.dry) return (await probe()) as T;
    const pause = Number(process.env.MQT_POLL_MS ?? 10_000);
    const tries = Math.ceil((minutes * 60_000) / Math.max(pause, 10_000));
    this.log(`  waiting: ${what}`);
    for (let i = 0; i < tries; i++) {
      const v = await probe();
      if (v !== null) return v;
      await Bun.sleep(pause);
    }
    throw new Error(`gave up after ${minutes} min waiting for ${what}; run the script again to continue`);
  }

  // ── setup ────────────────────────────────────────────────────────────────────────────────────────────────

  async preflight(): Promise<Preflight> {
    const source = await this.json<Ruleset>(["api", `repos/${SOURCE}/rulesets/${SOURCE_RULESET}`], { dry: '{"rules":[],"bypass_actors":[]}' });
    const settings = await this.json<Record<string, unknown>>(["api", `repos/${SOURCE}`], { dry: "{}" });
    const input = await this.call(["api", "graphql", "-f", 'query={__type(name:"EnqueuePullRequestInput"){inputFields{name}}}', "--jq", "[.data.__type.inputFields[].name]|join(\", \")"], {
      dry: "pullRequestId, jump, expectedHeadOid",
    });
    const repo = await this.call(["api", `repos/${REPO}`, "--jq", ".full_name"], { soft: true, dry: REPO });
    const gpg = this.dry ? "true" : (await run(["git", "config", "--get", "commit.gpgsign"])).out;
    return { source, settings, input, repo, signs: gpg === "true" };
  }

  async setup(p: Preflight) {
    if (!p.signs) throw new Error("commit.gpgsign is not true: the trial proves signed commits, set up signing first");
    if (p.repo.startsWith("ERROR")) {
      if (!/404|Not Found/.test(p.repo)) throw new Error(p.repo);
      await this.call(["repo", "create", REPO, "--public", "--description", `${MARKER}. Safe to delete.`], { write: true });
    } else if (p.repo !== REPO) {
      // A renamed repository redirects: writes would land somewhere else.
      throw new Error(`refused: ${REPO} answers as ${p.repo}`);
    }
    if (!this.dry) {
      this.dir = mkdtempSync(join(tmpdir(), "merge-queue-trial-"));
      await run(["git", "init", "-q", "-b", "trial", this.dir]);
    }
    const main = await this.call(["api", `repos/${REPO}/git/ref/heads/main`, "--jq", ".object.sha"], { soft: true, dry: "" });
    if (main && !main.startsWith("ERROR")) {
      const readme = await this.call(["api", `repos/${REPO}/readme`, "-H", "Accept: application/vnd.github.raw"], { soft: true });
      if (!readme.includes(MARKER)) throw new Error(`refused: ${REPO} has a main branch this trial did not write; look at it before deleting it`);
    } else {
      const here = import.meta.dir;
      this.files({
        "README.md": `# merge-queue-trial\n\n${MARKER} (issue #1453). Nothing here is a product. The owner deletes it once the evidence is read.\n`,
        ".github/workflows/ci.yml": CI_YML,
        // The real one: the trial proves its merge_group half.
        ".github/workflows/pr.yml": readFileSync(join(here, "../.github/workflows/pr.yml"), "utf8"),
        "scripts/check-dco.sh": readFileSync(join(here, "check-dco.sh"), "utf8"),
        "scripts/check-pr-title.sh": readFileSync(join(here, "check-pr-title.sh"), "utf8"),
        "area/.keep": "",
      });
      await this.commit("chore: the trial's checks", { executable: ["scripts/check-dco.sh", "scripts/check-pr-title.sh"] });
      await this.push("main");
    }
    await this.api("PUT", `${TEAM_REPO}`, { permission: "maintain" });
    await this.squashSettings(String(p.settings.squash_merge_commit_title ?? ""), String(p.settings.squash_merge_commit_message ?? ""));
    await this.ruleset(p.source, {});
  }

  files(files: Record<string, string>) {
    if (this.dry) return;
    for (const [path, text] of Object.entries(files)) {
      mkdirSync(dirname(join(this.dir, path)), { recursive: true });
      writeFileSync(join(this.dir, path), text);
    }
  }

  async commit(message: string, o: { author?: string; executable?: string[] } = {}) {
    await this.call(["git", "add", "-A"]);
    if (o.executable) await this.call(["git", "update-index", "--chmod=+x", ...o.executable]);
    await this.call(["git", "commit", "-q", "-s", "-m", message, ...(o.author ? ["--author", o.author] : [])]);
  }

  push(branch: string) {
    return this.call(["git", "push", URL_, `HEAD:refs/heads/${branch}`], { write: true });
  }

  squashSettings(title: string, message: string) {
    return this.api("PATCH", `repos/${REPO}`, {
      squash_merge_commit_title: title || "COMMIT_OR_PR_TITLE",
      squash_merge_commit_message: message || "COMMIT_MESSAGES",
      allow_squash_merge: true,
      delete_branch_on_merge: true,
    });
  }

  /** atlas's `main` ruleset as it is, and the queue ruleset of .github/merge-queue.json beside it. `over` changes the
   * pull_request parameters, the strict up-to-date policy, or empties the bypass lists. */
  async ruleset(source: Ruleset, over: { review?: object; noBypass?: boolean; lax?: boolean }) {
    const main = {
      name: "main and release branches",
      target: "branch",
      enforcement: "active",
      conditions: source.conditions,
      bypass_actors: over.noBypass ? [] : source.bypass_actors,
      rules: (source.rules ?? []).map((r) => {
        if (r.type === "pull_request") return { ...r, parameters: { ...r.parameters, ...over.review } };
        if (r.type === "required_status_checks" && over.lax) return { ...r, parameters: { ...r.parameters, strict_required_status_checks_policy: false } };
        return r;
      }),
    };
    const queue = { ...queuePatch.apply[1].body, bypass_actors: main.bypass_actors };
    const list = await this.json<{ id: number; name: string }[] | null>(["api", `repos/${REPO}/rulesets`], { dry: "[]" });
    for (const body of [main, queue]) {
      const mine = list?.find((r) => r.name === body.name);
      await (mine ? this.api("PUT", `repos/${REPO}/rulesets/${mine.id}`, body) : this.api("POST", `repos/${REPO}/rulesets`, body));
    }
  }

  /** The rules the questions run under: atlas's, minus what the trial already found the queue cannot live with. */
  queueRules(source: Ruleset) {
    return this.ruleset(source, { review: this.ev.state.review === 0 ? RELAXED : undefined, lax: this.ev.state.lax === 1 });
  }

  // ── pull requests ────────────────────────────────────────────────────────────────────────────────────────

  mainSha() {
    return this.call(["api", `repos/${REPO}/git/ref/heads/main`, "--jq", ".object.sha"], { dry: "<main sha>" });
  }

  /** The open or merged pull request of `branch`, made from `base` with `files` when it does not exist yet. */
  async pr(branch: string, base: string, title: string, body: string, files: Record<string, string>, author?: string): Promise<number> {
    const found = await this.json<{ number: number }[]>(["pr", "list", "-R", REPO, "--head", branch, "--state", "all", "--json", "number"], { dry: "[]" });
    if (found?.length) return found[0].number;
    await this.call(["git", "fetch", "-q", URL_, "main"]);
    await this.call(["git", "checkout", "-q", "-f", "-B", branch, base]);
    this.files(files);
    await this.commit(title, { author });
    if (author) {
      this.files({ [`area/${branch}-2`]: `second commit of ${branch}\n` });
      await this.commit(`test: a second commit of ${branch}`);
    }
    await this.push(branch);
    const url = await this.call(["pr", "create", "-R", REPO, "--base", "main", "--head", branch, "--title", title, "--body", body], {
      write: true,
      dry: `https://github.com/${REPO}/pull/${this.calls.length}`,
    });
    return Number(url.split("/").pop());
  }

  async view(n: number): Promise<View> {
    const v = await this.json<View>(["pr", "view", String(n), "-R", REPO, "--json", "id,number,state,title,body,headRefOid,mergeCommit,closingIssuesReferences,url"], {
      dry: JSON.stringify({ id: `PR_${n}`, number: n, state: "OPEN", title: "t", body: "", headRefOid: "<head>", mergeCommit: null, closingIssuesReferences: [], url: `https://github.com/${REPO}/pull/${n}` }),
    });
    this.ids.add(v.id);
    return v;
  }

  async green(n: number): Promise<View> {
    const v = await this.view(n);
    await this.wait(`the required checks of #${n}`, async () => {
      const runs = await this.json<{ name: string; conclusion: string | null }[]>(
        ["api", `repos/${REPO}/commits/${v.headRefOid}/check-runs?per_page=50`, "--jq", "[.check_runs[]|{name,conclusion}]"],
        { dry: JSON.stringify(REQUIRED.map((name) => ({ name, conclusion: "success" }))) },
      );
      return REQUIRED.every((name) => runs.some((r) => r.name === name && r.conclusion === "success")) ? true : null;
    });
    return v;
  }

  async entry(v: View): Promise<{ state: string; position: number } | null> {
    this.ids.add(v.id);
    const raw = await this.call(
      ["api", "graphql", "-f", "query=query($node:ID!){node(id:$node){... on PullRequest{mergeQueueEntry{state position}}}}", "-f", `node=${v.id}`, "--jq", ".data.node.mergeQueueEntry"],
      { dry: "null" },
    );
    return raw && raw !== "null" ? JSON.parse(raw) : null;
  }

  /** "" when it entered the queue, else GitHub's refusal. */
  async enqueue(v: View): Promise<string> {
    if (await this.entry(v)) return "";
    const r = await this.call(
      ["api", "graphql", "-f", "query=mutation($id:ID!,$oid:GitObjectID!){enqueuePullRequest(input:{pullRequestId:$id,expectedHeadOid:$oid}){mergeQueueEntry{position}}}", "-f", `id=${v.id}`, "-f", `oid=${v.headRefOid}`],
      { write: true, soft: true, dry: "{}" },
    );
    this.ev.state[`enqueued${v.number}`] ??= Date.now();
    return r.startsWith("ERROR") ? r.slice(6) : "";
  }

  /** Merged, or thrown out of the queue. */
  settled(n: number): Promise<{ view: View; merged: boolean; seconds: number }> {
    let outside = 0;
    return this.wait(`#${n} to leave the queue`, async () => {
      const view = await this.view(n);
      const merged = view.state === "MERGED" || this.dry;
      if (!merged) {
        if (await this.entry(view)) outside = 0;
        else outside++;
        // Two looks in a row outside the queue: GitHub drops the entry a moment before it reports the merge.
        if (outside < 2) return null;
      }
      return { view, merged, seconds: Math.round((Date.now() - Number(this.ev.state[`enqueued${n}`] ?? Date.now())) / 1000) };
    }, 15);
  }

  async landed(v: View) {
    const sha = v.mergeCommit?.oid ?? "<merge sha>";
    const c = await this.json<{ commit: { message: string; verification: { verified: boolean; reason: string } } }>(["api", `repos/${REPO}/commits/${sha}`], {
      dry: '{"commit":{"message":"","verification":{"verified":true,"reason":"valid"}}}',
    });
    return { sha, message: c.commit.message.replaceAll("\r\n", "\n").trimEnd(), verification: c.commit.verification, url: `https://github.com/${REPO}/commit/${sha}` };
  }

  row(id: string, question: string, expected: string, seen: string, link: string, pass: boolean) {
    if (this.dry) return;
    this.ev.rows = [...this.ev.rows.filter((r) => r.id !== id), { id, question, expected, seen, link, pass }];
    this.log(`${pass ? "pass" : "FAIL"} ${id}: ${seen}`);
    this.save();
  }

  done(...ids: string[]) {
    return ids.every((id) => this.ev.rows.some((r) => r.id === id));
  }

  /** Exactly what pr:merge would write for this pull request. */
  async wanted(v: View) {
    const linked = v.closingIssuesReferences.map((i) => `${i.repository.owner.login}/${i.repository.name}#${i.number}`);
    const name = this.dry ? "Owner" : (await run(["git", "config", "--get", "user.name"])).out;
    const email = this.dry ? "owner@example.org" : (await run(["git", "config", "--get", "user.email"])).out;
    const subject = `${v.title} (#${v.number})`;
    const body = squashBody(linked, REPO, { name, email });
    return { subject, body, message: `${subject}\n\n${body}` };
  }

  /** The PR body becomes pr:merge's squash body; what the author wrote is kept in a comment. */
  async writeBody(n: number) {
    const v = await this.view(n);
    const { body } = await this.wanted(v);
    if (v.body.replaceAll("\r\n", "\n").trimEnd() === body) return;
    await this.call(["pr", "comment", String(n), "-R", REPO, "--body", `Description before queueing:\n\n${v.body}`], { write: true });
    await this.call(["pr", "edit", String(n), "-R", REPO, "--body", body], { write: true });
  }

  async issue(title: string): Promise<number> {
    const found = await this.json<{ number: number; title: string }[]>(["issue", "list", "-R", REPO, "--state", "all", "--json", "number,title"], { dry: "[]" });
    const have = found?.find((i) => i.title === title);
    if (have) return have.number;
    const url = await this.call(["issue", "create", "-R", REPO, "--title", title, "--body", "For the trial."], { write: true, dry: `https://github.com/${REPO}/issues/1` });
    return Number(url.split("/").pop());
  }

  // ── the questions ────────────────────────────────────────────────────────────────────────────────────────

  async questions(p: Preflight) {
    const source = p.source;
    const state = this.ev.state;
    this.row(
      "inputs",
      "Can the squash subject and body be passed when enqueueing?",
      "no: enqueuePullRequest takes no commit message",
      `enqueuePullRequest input: ${p.input}`,
      "https://docs.github.com/en/graphql/reference/mutations#enqueuepullrequest",
      !/commitHeadline|commitBody/.test(p.input),
    );

    // Two pull requests from one base: the second is behind once the first lands.
    if (!state.base) state.base = await this.mainSha();
    const base = String(state.base);
    const n1 = await this.issue("trial: closed by the first pull request");
    const first = await this.pr("t1", base, "feat: the first of two compatible changes", `A description.\n\nCloses #${n1}`, { "area/t1": "key=t1\n" }, "Trial Helper <trial-helper@users.noreply.github.com>");
    const second = await this.pr("t2", base, "fix: the second of two compatible changes", `A description.\n\nCloses #${await this.issue("trial: closed by the second pull request")}`, { "area/t2": "key=t2\n" });

    if (!this.done("approvals", "signed", "dco", "atlas-settings-message", "closes")) {
      const v = await this.green(first);
      if (v.state === "OPEN") {
        const refusal = await this.enqueue(v);
        this.row(
          "approvals",
          "Can a bypass actor enqueue under atlas's ruleset (2 approvals) with none?",
          "unknown before the trial; atlas needs yes, or a change of the review rule",
          refusal || "enqueued with no approval",
          v.url,
          !refusal,
        );
        if (refusal) {
          state.review = 0;
          await this.queueRules(source);
          const again = await this.enqueue(v);
          if (again) throw new Error(`cannot enqueue even with no approval rule: ${again}`);
        }
      }
      const s = await this.settled(first);
      if (!s.merged) {
        this.row("first-lands", "Does a pull request with green checks get through the queue?", "merged", "thrown out of the queue", s.view.url, false);
        throw new Error(`#${first} was thrown out of the queue; look at its checks: ${s.view.url}`);
      }
      const c = await this.landed(s.view);
      this.row("signed", "Is the commit the queue writes signed (required_signatures)?", "verified", `verified=${c.verification.verified} (${c.verification.reason})`, c.url, c.verification.verified);
      const signoffs = c.message.split("\n").filter((l) => l.startsWith("Signed-off-by:"));
      this.row("dco", "Is a DCO sign-off in the commit on main (atlas's squash settings)?", "at least one Signed-off-by line", signoffs.join(" | ") || "none", c.url, signoffs.length > 0);
      const want = await this.wanted(s.view);
      this.row("atlas-settings-message", "With atlas's squash settings, is the message what pr:merge computes?", "no: GitHub joins the commit messages", JSON.stringify(c.message), c.url, c.message !== want.message);
      const i = await this.call(["api", `repos/${REPO}/issues/${n1}`, "--jq", ".state"], { dry: "closed" });
      this.row("closes", "Does a closing line close its issue when the queue merges?", "closed", i, `https://github.com/${REPO}/issues/${n1}`, i === "closed");
    }
    await this.queueRules(source);

    await this.squashSettings("PR_TITLE", "PR_BODY");
    if (!this.done("exact-message", "behind", "wait", "queue-run")) {
      await this.writeBody(second);
      const v = await this.green(second);
      if (v.state === "OPEN") {
        const refusal = await this.enqueue(v);
        if (refusal) {
          this.row("strict", "Does the queue take a pull request that is behind main with strict up-to-date on?", "yes", refusal, v.url, false);
          state.lax = 1;
          await this.queueRules(source);
          const again = await this.enqueue(v);
          if (again) throw new Error(`#${second}: ${again}`);
        }
      }
      const s = await this.settled(second);
      const c = await this.landed(s.view);
      const want = await this.wanted(s.view);
      this.row("exact-message", "With PR_TITLE/PR_BODY and pr:merge's text in the PR, is the commit exactly it?", JSON.stringify(want.message), JSON.stringify(c.message), c.url, c.message === want.message);
      this.row("behind", "Does a pull request behind main land without a base merge (strict up-to-date on)?", "merged, its head never updated", s.merged ? `merged, head ${s.view.headRefOid.slice(0, 8)} unchanged` : "thrown out", s.view.url, s.merged && s.view.headRefOid === v.headRefOid);
      this.row("wait", "How long from enqueue to merged (checks here take about 1 min)?", "one run of the checks", `${s.seconds} s`, s.view.url, s.merged);
      const runs = await this.call(["api", `repos/${REPO}/actions/runs?head_sha=${c.sha}&per_page=50`, "--jq", '[.workflow_runs[]|"\\(.path|split("/")|last):\\(.event):\\(.conclusion)"]|sort|join(" ")'], {
        dry: "ci.yml:merge_group:success ci.yml:push:null",
      });
      this.row("queue-run", "Is the queue run's head the commit on main (ci-tested.sh, ci-passed.sh)?", "ci.yml:merge_group:success at the merged sha, and a push run", runs, c.url, runs.includes("ci.yml:merge_group:success"));
    }

    if (!this.done("edit-after-enqueue")) {
      const n = await this.pr("t3", await this.mainSha(), "docs: a body edited while queued", "Original body.", { "area/t3": "key=t3\n" });
      await this.writeBody(n);
      const v = await this.green(n);
      if (v.state === "OPEN") {
        const refusal = await this.enqueue(v);
        if (refusal) throw new Error(`#${n}: ${refusal}`);
        await this.call(["pr", "edit", String(n), "-R", REPO, "--body", "EDITED WHILE QUEUED"], { write: true });
      }
      const s = await this.settled(n);
      const c = await this.landed(s.view);
      const moved = c.message.includes("EDITED WHILE QUEUED");
      this.row("edit-after-enqueue", "Does editing the PR body after enqueueing change the commit?", "no: the message is fixed at enqueue", moved ? "yes, the edit landed" : "no, the enqueued text landed", c.url, s.merged && !moved);
    }

    if (!this.done("red-queue")) {
      const sha = await this.mainSha();
      const a = await this.pr("red-a", sha, "test: takes a key", "a", { "area/red-a": "key=same\n" });
      const b = await this.pr("red-b", sha, "test: takes the same key", "b", { "area/red-b": "key=same\n" });
      const c = await this.pr("red-c", sha, "test: an innocent third", "c", { "area/red-c": "key=c\n" });
      const views = [await this.green(a), await this.green(b), await this.green(c)];
      for (const v of views) if (v.state === "OPEN") await this.enqueue(v);
      const [ra, rb, rc] = [await this.settled(a), await this.settled(b), await this.settled(c)];
      const seen = `a ${ra.merged ? "merged" : "out"}, b ${rb.merged ? "merged" : "out"}, c ${rc.merged ? "merged" : "out"} (${rc.seconds} s)`;
      this.row("red-queue", "Does a red queue run throw out only the guilty pull request (b conflicts with a, c is innocent)?", "a merged, b out, c merged", seen, rb.view.url, ra.merged && !rb.merged && rc.merged);
    }

    if (!this.done("lost-runner")) {
      const n = await this.pr("lost", await this.mainSha(), "test: a runner lost in the queue", "lost", { "area/lost": "lost-runner\n" });
      const v = await this.green(n);
      if (v.state === "OPEN") await this.enqueue(v);
      const s = await this.settled(n);
      const id = await this.call(["api", `repos/${REPO}/actions/runs?event=merge_group&per_page=30`, "--jq", `[.workflow_runs[]|select((.head_branch|contains("pr-${n}-")) and .name=="CI")][0].id`], { dry: "1" });
      let after = "no queue run found";
      if (/^\d+$/.test(id)) {
        await this.call(["run", "rerun", id, "--failed", "-R", REPO], { write: true, soft: true });
        if (!this.dry) await Bun.sleep(Number(process.env.MQT_POLL_MS ?? 90_000));
        const again = await this.view(n);
        after = `after rerunning the failed job: ${again.state}, ${(await this.entry(again)) ? "back in the queue" : "not in the queue"}`;
      }
      this.row("lost-runner", "A job fails once in the queue (stand-in for a lost runner): is the pull request kept?", "thrown out, and a rerun does not bring it back: it must be enqueued again", `${s.merged ? "merged" : "thrown out"}; ${after}`, s.view.url, !s.merged && !after.includes("back in"));
      await this.call(["pr", "close", String(n), "-R", REPO], { write: true, soft: true });
    }

    const last = await this.pr("last", await this.mainSha(), "chore: the direct merge", "Original body.", { "area/last": "key=last\n" });
    if (!this.done("who-may-enqueue")) {
      await this.ruleset(source, { noBypass: true });
      const v = await this.green(last);
      const refusal = await this.enqueue(v);
      this.row(
        "who-may-enqueue",
        "Without the bypass and without approvals, is enqueueing refused (what a plain writer sees)?",
        "refused: 2 approvals required",
        refusal || "enqueued",
        v.url,
        !!refusal,
      );
      if (!refusal) await this.call(["api", "graphql", "-f", "query=mutation($id:ID!){dequeuePullRequest(input:{id:$id}){clientMutationId}}", "-f", `id=${v.id}`], { write: true, soft: true });
      await this.queueRules(source);
    }
    if (!this.done("direct-merge")) {
      // atlas's own rules again: only the bypass can merge now.
      await this.ruleset(source, {});
      const v = await this.green(last);
      const want = await this.wanted(v);
      if (v.state === "OPEN") {
        await this.call(["pr", "merge", String(last), "-R", REPO, "--squash", "--admin", "--match-head-commit", v.headRefOid, "--subject", want.subject, "--body", want.body], { write: true, soft: true });
      }
      const after = await this.view(last);
      const c = after.state === "MERGED" || this.dry ? await this.landed(after) : null;
      this.row(
        "direct-merge",
        "With the queue on, does today's bypass merge (gh pr merge --admin) still work and write the exact message?",
        "merged at once with that message",
        c ? JSON.stringify(c.message) : `not merged: ${after.state}`,
        c?.url ?? v.url,
        c?.message === want.message,
      );
    }
  }
}

type Ruleset = { conditions: object; bypass_actors: object[]; rules: { type: string; parameters?: object }[] };
type View = {
  id: string;
  number: number;
  state: string;
  title: string;
  body: string;
  headRefOid: string;
  mergeCommit: { oid: string } | null;
  closingIssuesReferences: { number: number; repository: { name: string; owner: { login: string } } }[];
  url: string;
};

const RELAXED = { required_approving_review_count: 0, require_last_push_approval: false, require_extra_approval_for_unattributed_changes: false };

if (import.meta.main) {
  const argv = process.argv.slice(2);
  const out = argv.includes("--out") ? argv.splice(argv.indexOf("--out"), 2)[1] : DEFAULT_OUT;
  const unknown = argv.filter((a) => !["--dry-run", "--preflight", "--json"].includes(a));
  if (unknown.length || !out) {
    console.error(`merge-queue-trial: unexpected ${unknown.join(" ") || "--out without a file"}\nusage: bun scripts/merge-queue-trial.ts [--preflight | --dry-run] [--json] [--out <file>]\nIt writes only to ${REPO}.`);
    process.exit(2);
  }
  const json = argv.includes("--json");
  const t = new Trial(argv.includes("--dry-run"), out, (s) => console.error(s));
  let error: string | undefined;
  try {
    const p = await t.preflight();
    if (argv.includes("--preflight")) {
      const report = { repo: p.repo.startsWith("ERROR") ? "missing" : p.repo, signs: p.signs, enqueueInput: p.input, sourceRules: p.source.rules.map((r) => r.type) };
      console.log(json ? JSON.stringify(report, null, 2) : Object.entries(report).map(([k, v]) => `${k}: ${v}`).join("\n"));
      process.exit(0);
    }
    await t.setup(p);
    await t.questions(p);
  } catch (e) {
    error = e instanceof Error ? e.message : String(e);
  }
  t.save();
  if (t.dry) console.log(json ? JSON.stringify({ repo: REPO, calls: t.calls, error }, null, 2) : t.calls.join("\n"));
  else if (json) console.log(JSON.stringify({ ...t.ev, error }, null, 2));
  else {
    for (const r of t.ev.rows) console.log(`${r.pass ? "pass" : "FAIL"}  ${r.question}\n      expected: ${r.expected}\n      seen:     ${r.seen}\n      ${r.link}`);
    console.log(`\nevidence: ${out}\ndelete the repository when read: gh repo delete ${REPO} --yes`);
  }
  if (error) console.error(`merge-queue-trial: ${error}`);
  process.exit(error || (!t.dry && t.ev.rows.some((r) => !r.pass)) ? 1 : 0);
}
