// The merge queue trial against a fake GitHub: a small model of the replies it reads (never the real service), and a
// local bare repository in place of the real one. What is checked is what the script may write, that a rerun writes
// nothing again, and that each question's row follows what GitHub answered.
import { describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { assertWrite, REPO, type Row } from "./merge-queue-trial";

const script = join(import.meta.dir, "merge-queue-trial.ts");

describe("assertWrite: only the trial repository is ever written", () => {
  const ids = new Set(["PR_1"]);
  const refused = [
    ["repo", "create", "codeatlasdev/atlas"],
    ["api", "-X", "PUT", "repos/codeatlasdev/atlas/rulesets/25031985"],
    ["api", "-X", "PATCH", `repos/${REPO}-2`],
    ["api", "-X", "PATCH", `repos/${REPO}/../atlas`],
    ["api", "-X", "PUT", "orgs/codeatlasdev/teams/atlas-maintainers/repos/codeatlasdev/atlas"],
    ["api", "-X", "PUT", "orgs/codeatlasdev/teams/atlas-maintainers/memberships/x"],
    ["api", "graphql", "-f", "query=mutation", "-f", "id=PR_of_another_repo"],
    ["api", "graphql", "-f", "query=mutation"],
    ["pr", "merge", "1", "-R", "codeatlasdev/atlas"],
    ["pr", "merge", "1"],
    ["pr", "merge", "https://github.com/codeatlasdev/atlas/pull/1", "-R", REPO],
    ["pr", "close", "1", "-R", REPO, "-R", "codeatlasdev/atlas"],
    ["secret", "set", "X", "-R", REPO],
    ["git", "push", "origin", "HEAD:refs/heads/main"],
    ["git", "push", "https://github.com/codeatlasdev/atlas.git", "HEAD:refs/heads/x"],
  ];
  for (const argv of refused) test(`refuses ${argv.join(" ")}`, () => expect(() => assertWrite(argv, ids)).toThrow("refused"));
  test("lets the trial's own writes through", () => {
    for (const argv of [
      ["repo", "create", REPO, "--public"],
      ["api", "-X", "POST", `repos/${REPO}/rulesets`],
      ["api", "graphql", "-f", "query=mutation", "-f", "id=PR_1"],
      ["pr", "merge", "1", "-R", REPO, "--squash"],
      ["git", "push", `https://github.com/${REPO}.git`, "HEAD:refs/heads/main"],
    ]) {
      expect(() => assertWrite(argv, ids)).not.toThrow();
    }
  });
});

// The fake: a repository that does not exist until created, and a queue that judges at once, as GitHub was read to.
const FAKE_GH = `
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const dir = import.meta.dir, bare = join(dir, "bare.git");
const a = process.argv.slice(2);
appendFileSync(join(dir, "calls.jsonl"), JSON.stringify(a) + "\\n");
const file = join(dir, "state.json");
const s = JSON.parse(readFileSync(file, "utf8"));
const save = () => writeFileSync(file, JSON.stringify(s));
const out = (v) => { save(); console.log(typeof v === "string" ? v : JSON.stringify(v)); process.exit(0); };
const fail = (m) => { save(); console.error(m); process.exit(1); };
const git = (...args) => Bun.spawnSync(["git", "-C", bare, ...args]).stdout.toString().trim();
const flag = (f) => a[a.indexOf(f) + 1];
const field = (k) => a.find((x) => x.startsWith(k + "="))?.slice(k.length + 1);
const stdin = a.includes("--input") ? JSON.parse(await Bun.stdin.text()) : null;
const pr = () => s.prs.find((p) => p.number === Number(a[2]));
const signoff = (b) => git("log", "--format=%B", "main.." + b).split("\\n").filter((l) => l.startsWith("Signed-off-by"));
const main = () => s.rulesets["main and release branches"];
const bypass = () => main().bypass_actors.length > 0;
const land = (p, message) => {
  const sha = "f".repeat(38) + String(p.number).padStart(2, "0");
  s.commits[sha] = message;
  p.state = "MERGED"; p.mergeCommit = { oid: sha };
  for (const m of p.body.matchAll(/Closes #(\\d+)/g)) s.closed.push(Number(m[1]));
};
if (a[0] === "repo") { Bun.spawnSync(["git", "init", "-q", "--bare", "-b", "main", bare]); s.created = true; out(""); }
if (a[0] === "issue" && a[1] === "list") out(s.issues);
if (a[0] === "issue") { const n = ++s.n; s.issues.push({ number: n, title: flag("--title") }); out("https://github.com/x/issues/" + n); }
if (a[0] === "run") { s.reruns++; out(""); }
if (a[0] === "pr") {
  if (a[1] === "list") out(s.prs.filter((p) => p.branch === flag("--head")));
  if (a[1] === "create") {
    const n = ++s.n, branch = flag("--head");
    s.prs.push({ id: "PR_" + n, number: n, branch, state: "OPEN", title: flag("--title"), body: flag("--body"), headRefOid: git("rev-parse", branch), mergeCommit: null, url: "https://github.com/x/pull/" + n });
    out("https://github.com/x/pull/" + n);
  }
  if (a[1] === "view") out({ ...pr(), closingIssuesReferences: [...pr().body.matchAll(/Closes #(\\d+)/g)].map((m) => ({ number: Number(m[1]), repository: { name: "merge-queue-trial", owner: { login: "codeatlasdev" } } })) });
  if (a[1] === "edit") { pr().body = flag("--body"); out(""); }
  if (a[1] === "close") { pr().state = "CLOSED"; out(""); }
  if (a[1] === "comment") out("");
  if (a[1] === "merge") { land(pr(), flag("--subject") + "\\n\\n" + flag("--body")); out(""); }
}
if (a[1] === "graphql") {
  const q = field("query");
  if (q.includes("__type")) out("pullRequestId, jump, expectedHeadOid");
  if (q.startsWith("query")) out("null");
  if (q.includes("dequeue")) out({});
  const p = s.prs.find((x) => x.id === field("id"));
  if (!bypass() && main().rules.find((r) => r.type === "pull_request").parameters.required_approving_review_count > 0) fail("2 approving reviews are required");
  const files = git("diff", "--name-only", "main", p.branch).split("\\n").map((f) => git("show", p.branch + ":" + f));
  const keys = files.filter((t) => t.startsWith("key="));
  if (files.includes("lost-runner") || keys.some((k) => s.keys.includes(k))) out({});
  s.keys.push(...keys);
  const exact = s.settings.squash_merge_commit_message === "PR_BODY";
  land(p, p.title + " (#" + p.number + ")\\n\\n" + (exact ? p.body : signoff(p.branch).join("\\n")));
  out({});
}
if (a[0] === "api") {
  const method = a[1] === "-X" ? a[2] : "GET";
  const path = method === "GET" ? a[1] : a[3];
  if (path === "repos/codeatlasdev/atlas/rulesets/25031985") out({ conditions: {}, bypass_actors: [{ actor_id: 1, actor_type: "Team" }], rules: [{ type: "pull_request", parameters: { required_approving_review_count: 2 } }, { type: "required_signatures" }] });
  if (path === "repos/codeatlasdev/atlas") out({ squash_merge_commit_title: "COMMIT_OR_PR_TITLE", squash_merge_commit_message: "COMMIT_MESSAGES" });
  const rest = path.replace("repos/codeatlasdev/merge-queue-trial", "");
  if (method === "PATCH") { s.settings = stdin; out({}); }
  if (path.startsWith("orgs/")) out("");
  if (rest === "") s.created ? out("codeatlasdev/merge-queue-trial") : fail("Not Found (HTTP 404)");
  if (rest === "/git/ref/heads/main") { const sha = git("rev-parse", "--verify", "-q", "main"); sha ? out(sha) : fail("Git Repository is empty. (HTTP 409)"); }
  if (rest === "/readme") out(git("show", "main:README.md"));
  if (rest.startsWith("/rulesets")) {
    if (method === "GET") out(Object.keys(s.rulesets).map((name, id) => ({ id, name })));
    s.rulesets[stdin.name] = stdin; out({ id: 9 });
  }
  if (rest.includes("/check-runs")) out(["CI", "Signed-off-by", "Conventional title"].map((name) => ({ name, conclusion: "success" })));
  if (rest.startsWith("/commits/")) out({ commit: { message: s.commits[rest.slice(9)], verification: { verified: true, reason: "valid" } } });
  if (rest.startsWith("/issues/")) out(s.closed.includes(Number(rest.slice(8))) ? "closed" : "open");
  if (rest.startsWith("/actions/runs")) out(rest.includes("event=merge_group") ? "77" : "ci.yml:merge_group:success");
}
fail("unexpected gh " + a.join(" "));
`;

function world() {
  const dir = mkdtempSync(join(tmpdir(), "mqt-test-"));
  writeFileSync(join(dir, "gh.mjs"), FAKE_GH);
  writeFileSync(join(dir, "state.json"), JSON.stringify({ n: 0, created: false, prs: [], issues: [], commits: {}, closed: [], keys: [], reruns: 0, settings: {}, rulesets: {} }));
  writeFileSync(join(dir, "calls.jsonl"), "");
  const key = join(dir, "key");
  Bun.spawnSync(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key]);
  const slash = (p: string) => p.replaceAll("\\", "/");
  // `insteadOf` sends the script's push and fetch of the real URL to the local bare repository.
  writeFileSync(
    join(dir, "gitconfig"),
    `[user]\n\tname = Matheus\n\temail = matheus@codeatlas.com.br\n\tsigningkey = ${slash(key)}\n[gpg]\n\tformat = ssh\n[commit]\n\tgpgsign = true\n[url "${slash(join(dir, "bare.git"))}"]\n\tinsteadOf = https://github.com/${REPO}.git\n`,
  );
  const out = join(dir, "evidence.json");
  const cli = (...args: string[]) => {
    const p = Bun.spawnSync([process.execPath, script, "--out", out, "--json", ...args], {
      env: { ...process.env, GH: join(dir, "gh.mjs"), GIT_CONFIG_GLOBAL: join(dir, "gitconfig"), GIT_CONFIG_SYSTEM: "/dev/null", MQT_POLL_MS: "1" },
    });
    return { code: p.exitCode, stderr: p.stderr.toString(), json: JSON.parse(p.stdout.toString() || "null") };
  };
  const calls = (): string[][] => readFileSync(join(dir, "calls.jsonl"), "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
  const state = (patch?: object) => {
    const s = JSON.parse(readFileSync(join(dir, "state.json"), "utf8"));
    if (patch) writeFileSync(join(dir, "state.json"), JSON.stringify({ ...s, ...patch }));
    return s;
  };
  return { dir, out, cli, calls, state };
}

const writes = (calls: string[][]) =>
  calls.filter((a) => (a[0] === "api" ? a[1] === "-X" || a.some((x) => x.startsWith("query=mutation")) : a[0] === "repo" || ["create", "edit", "comment", "close", "merge", "rerun"].includes(a[1])));

test("a whole run answers every question, writes only to the trial, and a rerun writes nothing new", () => {
  const w = world();
  const first = w.cli();
  expect(first.stderr).not.toContain("merge-queue-trial:");
  expect(first.json.rows.filter((r: Row) => !r.pass)).toEqual([]);
  expect(first.json.rows.map((r: Row) => r.id).sort()).toEqual(
    ["approvals", "atlas-settings-message", "behind", "closes", "dco", "direct-merge", "edit-after-enqueue", "exact-message", "inputs", "lost-runner", "queue-run", "red-queue", "signed", "wait", "who-may-enqueue"],
  );
  expect(first.code).toBe(0);
  expect(Object.keys(w.state().rulesets).sort()).toEqual(["main and release branches", "merge queue on main"]);
  for (const call of writes(w.calls())) expect(call.join(" ")).not.toMatch(/repos\/codeatlasdev\/atlas(\/|\s|$)/);
  const before = w.state();
  const done = writes(w.calls()).length;
  const second = w.cli();
  expect(second.code).toBe(0);
  const again = writes(w.calls()).slice(done);
  // Settings and rulesets are set again (same values); nothing is created, queued or merged a second time.
  expect(again.filter((a) => a[0] !== "api" || a.some((x) => x.startsWith("query=")))).toEqual([]);
  expect(w.state().prs).toEqual(before.prs);
}, 60_000);

test("a repository somebody else filled is left alone: no write at all", () => {
  const w = world();
  const bare = join(w.dir, "bare.git");
  Bun.spawnSync(["git", "init", "-q", "--bare", "-b", "main", bare]);
  const tree = Bun.spawnSync(["git", "-C", bare, "mktree"], { stdin: new Uint8Array() }).stdout.toString().trim();
  const commit = Bun.spawnSync(["git", "-C", bare, "-c", "user.name=a", "-c", "user.email=a@b.co", "commit-tree", tree, "-m", "x"]).stdout.toString().trim();
  Bun.spawnSync(["git", "-C", bare, "update-ref", "refs/heads/main", commit]);
  w.state({ created: true });
  const r = w.cli();
  expect(r.code).toBe(1);
  expect(r.json.error).toContain("did not write");
  expect(writes(w.calls())).toEqual([]);
}, 30_000);

test("--dry-run calls nothing and lists the writes", () => {
  const w = world();
  const r = w.cli("--dry-run");
  expect(r.code).toBe(0);
  expect(w.calls()).toEqual([]);
  expect(r.json.calls.filter((c: string) => c.startsWith("write")).length).toBeGreaterThan(20);
}, 30_000);
