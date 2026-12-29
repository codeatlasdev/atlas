// The local proof: a tree that a whole `bun run check` or `check:changed` run passed on (scripts/checks/run.ts writes
// it, never for `--only`, a failed run or a tree that changed meanwhile). While CI is off it is the gate:
// `bun run pr:merge` and an alpha release refuse without it.
// Usage: bun scripts/checks/proof.ts <rev>     exit 0 and the proof of <rev>'s tree, else exit 1.
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

/** A pass older than this is stale whatever the tree says (run.ts removes the files). */
export const TTL_MS = 24 * 3600_000;

interface GateProof {
  by: string;
  at: string;
  /** `bun run check` or `bun run check:changed …`. */
  id: string;
  /** The commit the changed files were taken against; null: every check ran. */
  base: string | null;
}

function git(cwd: string, ...args: string[]): string | null {
  const r = Bun.spawnSync(["git", ...args], { cwd, stdout: "pipe", stderr: "pipe" });
  return r.exitCode === 0 ? r.stdout.toString().trim() : null;
}

function fileOf(cwd: string, tree: string): string | null {
  const dir = git(cwd, "rev-parse", "--git-common-dir");
  return dir === null ? null : join(resolve(cwd, dir), "atlas-proofs", `gate-${tree}.json`);
}

export function recordGate(cwd: string, tree: string, proof: GateProof | null) {
  const file = fileOf(cwd, tree);
  if (!file) return;
  if (!proof) return rmSync(file, { force: true });
  mkdirSync(join(file, ".."), { recursive: true });
  writeFileSync(file, `${JSON.stringify(proof, null, 2)}\n`);
}

/** What proves `tree` for a change going onto `onto`: a run of everything, or of what differs from a commit `onto`
 * already has (a narrower `--base` leaves commits of the change unchecked, so it proves nothing here). */
export function localProof(cwd: string, tree: string, onto: string): string | undefined {
  const file = fileOf(cwd, tree);
  if (!file || !existsSync(file)) return;
  const p = JSON.parse(readFileSync(file, "utf8")) as GateProof;
  if (!(Date.now() - Date.parse(p.at) < TTL_MS)) return;
  if (p.base !== null && git(cwd, "merge-base", "--is-ancestor", p.base, onto) === null) return;
  return `${p.id}${p.base ? ` against ${p.base.slice(0, 8)}` : ""} (${p.by}, ${p.at})`;
}

if (import.meta.main) {
  const rev = process.argv[2] ?? "HEAD";
  const tree = git(process.cwd(), "rev-parse", "--verify", `${rev}^{tree}`);
  const proof = tree && localProof(process.cwd(), tree, rev);
  if (proof) console.log(`local proof of ${rev}: ${proof}`);
  else {
    console.error(`✗ no local proof of the tree of ${rev} from the last 24 h. In a clean checkout of it, run: bun run check`);
    process.exit(1);
  }
}
