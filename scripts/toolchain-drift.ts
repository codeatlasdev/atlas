// Toolchains that Dependabot never moves, against their latest stable release (docs/contributing.md, "Updating
// dependencies"): Rust (rust-toolchain.toml), Go (the push relay's go.mod), Flutter (apps/mobile/pubspec.yaml),
// tauri-cli (scripts/setup.ts) and Bun (.bun-version). Each new release waits 7 days before it is offered, like Dependabot's cooldown
// (.github/dependabot.yml), so a yanked or compromised release is caught upstream first.
//   bun scripts/toolchain-drift.ts               print the table (also `bun scripts/deps.ts toolchains`)
//   bun scripts/toolchain-drift.ts --sync-issue  the same, then keep ONE open issue labelled `dependencies` in step with
//                                                it: created when something is behind, edited in place, closed when
//                                                nothing is (the weekly .github/workflows/toolchain-drift.yml; needs gh
//                                                and GH_TOKEN with `issues: write`)
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ghOut } from "./gh";

export const COOLDOWN_DAYS = 7;
const DAY = 86_400_000;
/** First line of the issue body: how the workflow finds its own issue among the others labelled `dependencies`. */
export const MARKER = "<!-- toolchain-drift -->";
export const TITLE = "Toolchains behind their latest stable release";

export type Toolchain = "rust" | "go" | "flutter" | "tauri-cli" | "bun";
export type Input = { name: string; pinned: string; latest: string; releasedAt: string | null; where: string; note?: string };
export type Row = Input & {
  status: "current" | "behind" | "cooldown";
  /** The first day (UTC, YYYY-MM-DD) the release is old enough; null when its date is unknown. */
  bumpFrom: string | null;
};

/** Negative, zero or positive like a comparator; compares dotted numbers (1.27.4 < 1.27.10). */
export function compareVersions(a: string, b: string): number {
  const x = a.split(".").map(Number);
  const y = b.split(".").map(Number);
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/** Equal or ahead is current; behind is `cooldown` while the latest release is younger than 7 days (or undated), else `behind`. */
export function classify(i: Input, now: Date): Row {
  if (compareVersions(i.pinned, i.latest) >= 0) return { ...i, status: "current", bumpFrom: null };
  if (i.releasedAt === null) return { ...i, status: "cooldown", bumpFrom: null };
  const ready = new Date(i.releasedAt).getTime() + COOLDOWN_DAYS * DAY;
  return { ...i, status: now.getTime() < ready ? "cooldown" : "behind", bumpFrom: new Date(ready).toISOString().slice(0, 10) };
}

function verdict(r: Row): string {
  const base = r.status === "behind" ? "bump now" : r.bumpFrom ? `in cooldown until ${r.bumpFrom}` : "release date unknown";
  return r.note ? `${base}: ${r.note}` : base;
}

/** The issue body, or null when no toolchain is behind. The same rows give the same text, so an unchanged issue is not edited. */
export function issueBody(rows: Row[]): string | null {
  const behind = rows.filter((r) => r.status !== "current");
  if (behind.length === 0) return null;
  return [
    MARKER,
    "These pinned toolchains are behind their latest stable release. Dependabot does not move them, so they move by hand ([Updating dependencies](https://github.com/codeatlasdev/atlas/blob/main/docs/contributing.md#updating-dependencies)). A release younger than 7 days waits, like every other dependency.",
    "",
    "| Toolchain | Pinned | Latest stable | Released | Where | Status |",
    "|---|---|---|---|---|---|",
    ...behind.map((r) => `| ${r.name} | ${r.pinned} | ${r.latest} | ${r.releasedAt?.slice(0, 10) ?? "unknown"} | \`${r.where}\` | ${verdict(r)} |`),
    "",
    "This issue is kept by the `Toolchain drift` workflow (`scripts/toolchain-drift.ts`): it edits this list weekly and closes the issue when nothing is behind.",
  ].join("\n");
}

type Gh = (...args: string[]) => Promise<string>;

/** Brings the one open issue of the workflow in step with `rows`: create, edit in place, or close; never a second one. */
export async function sync(rows: Row[], gh: Gh = ghOut): Promise<void> {
  const open: { number: number; body: string }[] = JSON.parse(await gh("issue", "list", "--state", "open", "--label", "dependencies", "--limit", "100", "--json", "number,body"));
  const mine = open.filter((i) => i.body.includes(MARKER)).sort((a, b) => a.number - b.number);
  const body = issueBody(rows);
  if (body === null) {
    for (const i of mine) await gh("issue", "close", String(i.number), "--comment", "Every pinned toolchain is on its latest stable release.");
    return;
  }
  if (mine.length === 0) {
    await gh("issue", "create", "--title", TITLE, "--label", "dependencies", "--body", body);
    return;
  }
  const [keep, ...dupes] = mine;
  if (keep.body !== body) await gh("issue", "edit", String(keep.number), "--body", body);
  for (const i of dupes) await gh("issue", "close", String(i.number), "--comment", `Duplicate of #${keep.number}.`);
}

// What the upstreams return (recorded in scripts/fixtures/toolchain-drift).

/** The stable channel manifest names the rustc version (`version = "1.100.1 (20ddd0171 2026-11-25)"`). */
export const latestRust = (manifest: string): string => manifest.match(/\[pkg\.rustc\]\s*\nversion = "(\d+\.\d+\.\d+)/)![1];
/** A versioned manifest (`channel-rust-1.100.1.toml`) is dated the day that release was published. */
export const rustReleaseDate = (manifest: string): string => manifest.match(/^date = "([^"]+)"/m)![1];
/** The download list is newest first; the first stable entry is the latest release. */
export function latestGo(json: string): string {
  const releases: { version: string; stable: boolean }[] = JSON.parse(json);
  return releases.find((v) => v.stable)!.version.slice(2);
}
/** go.dev/doc/devel/release: `<p id="go1.27.4">go1.27.4 (released 2026-11-10)`. */
export function goReleaseDate(html: string, version: string): string | null {
  const id = `id="go${version}"`;
  const at = html.indexOf(id);
  return at === -1 ? null : (html.slice(at, at + 200).match(/\(released (\d{4}-\d\d-\d\d)\)/)?.[1] ?? null);
}
/** The stable release `current_release.stable` points at. */
export function latestFlutter(json: string): { version: string; releasedAt: string } {
  const j: { current_release: { stable: string }; releases: { hash: string; version: string; release_date: string }[] } = JSON.parse(json);
  const r = j.releases.find((x) => x.hash === j.current_release.stable)!;
  return { version: r.version, releasedAt: r.release_date };
}
/** GitHub's `releases/latest` never returns a pre-release or the canary build: its tag is `bun-v1.5.0`. */
export function latestBun(json: string): { version: string; releasedAt: string } {
  const r: { tag_name: string; published_at: string } = JSON.parse(json);
  return { version: r.tag_name.replace(/^bun-v/, ""), releasedAt: r.published_at };
}
/** crates.io lists 3.0.0-alpha first: the newest version without a pre-release tag that is not yanked. */
export function latestCrate(json: string): { version: string; releasedAt: string } {
  const listed: { versions: { num: string; created_at: string; yanked: boolean }[] } = JSON.parse(json);
  const v = listed.versions
    .filter((x) => !x.yanked && !x.num.includes("-"))
    .sort((a, b) => compareVersions(b.num, a.num))[0];
  return { version: v.num, releasedAt: v.created_at };
}

/** tauri-cli stays on the minor of the `tauri` crate (scripts/setup.ts); another minor is not offered as a bump. */
export function crateMinorNote(tauriCrate: string, cliLatest: string): string | undefined {
  const minor = (v: string) => v.split(".").slice(0, 2).join(".");
  return minor(tauriCrate) === minor(cliLatest) ? undefined : `waits for the tauri crate, which Cargo.lock has on ${tauriCrate}`;
}

const file = (root: string, path: string) => readFileSync(join(root, path), "utf8");

/** The version each toolchain is pinned to, read from the file that owns it. */
export function pinned(root: string): Record<Toolchain, string> {
  return {
    rust: file(root, "rust-toolchain.toml").match(/^channel = "([^"]+)"/m)![1],
    go: file(root, "services/push-relay/go.mod").match(/^go (\S+)/m)![1],
    flutter: file(root, "apps/mobile/pubspec.yaml").match(/^ {2}flutter: *(\S+)/m)![1],
    "tauri-cli": file(root, "scripts/setup.ts").match(/^export const TAURI_CLI_VERSION = "([^"]+)"/m)![1],
    bun: file(root, ".bun-version").trim(),
  };
}

async function get(url: string): Promise<string> {
  // api.github.com answers 60 requests an hour per address without a token; the workflow has one.
  const token = url.startsWith("https://api.github.com/") ? process.env.GH_TOKEN : undefined;
  const r = await fetch(url, { headers: { "User-Agent": "atlas-toolchain-drift", ...(token ? { Authorization: `Bearer ${token}` } : {}) } });
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return r.text();
}

type Latest = { latest: string; releasedAt: string | null; note?: string };
const LATEST: Record<Toolchain, (root: string) => Promise<Latest>> = {
  async rust() {
    const latest = latestRust(await get("https://static.rust-lang.org/dist/channel-rust-stable.toml"));
    return { latest, releasedAt: rustReleaseDate(await get(`https://static.rust-lang.org/dist/channel-rust-${latest}.toml`)) };
  },
  async go() {
    const latest = latestGo(await get("https://go.dev/dl/?mode=json"));
    return { latest, releasedAt: goReleaseDate(await get("https://go.dev/doc/devel/release"), latest) };
  },
  async flutter() {
    const f = latestFlutter(await get("https://storage.googleapis.com/flutter_infra_release/releases/releases_linux.json"));
    return { latest: f.version, releasedAt: f.releasedAt };
  },
  async "tauri-cli"(root) {
    const c = latestCrate(await get("https://crates.io/api/v1/crates/tauri-cli/versions"));
    const tauri = file(root, "Cargo.lock").match(/name = "tauri"\nversion = "([^"]+)"/)![1];
    return { latest: c.version, releasedAt: c.releasedAt, note: crateMinorNote(tauri, c.version) };
  },
  async bun() {
    const b = latestBun(await get("https://api.github.com/repos/oven-sh/bun/releases/latest"));
    return { latest: b.version, releasedAt: b.releasedAt, note: "moves the bundle budget (apps/desktop/bundle-budget.json): bump with it" };
  },
};
const WHERE: Record<Toolchain, string> = {
  rust: "rust-toolchain.toml",
  go: "services/push-relay/go.mod",
  flutter: "apps/mobile/pubspec.yaml",
  "tauri-cli": "scripts/setup.ts",
  bun: ".bun-version",
};

/** Every toolchain against upstream; a toolchain whose upstream cannot be read is in `errors`, never silently current. */
export async function collect(root: string, now: Date): Promise<{ rows: Row[]; errors: string[] }> {
  const pins = pinned(root);
  const rows: Row[] = [];
  const errors: string[] = [];
  await Promise.all(
    (Object.keys(pins) as Toolchain[]).map(async (name) => {
      try {
        rows.push(classify({ name, pinned: pins[name], where: WHERE[name], ...(await LATEST[name](root)) }, now));
      } catch (e) {
        errors.push(`${name}: ${e instanceof Error ? e.message : String(e)}`);
      }
    }),
  );
  return { rows: rows.sort((a, b) => a.name.localeCompare(b.name)), errors };
}

if (import.meta.main) {
  const { rows, errors } = await collect(join(import.meta.dir, ".."), new Date());
  for (const r of rows) {
    const date = r.releasedAt?.slice(0, 10) ?? "unknown";
    console.log(r.status === "current" ? `${r.name.padEnd(10)}${r.pinned} (latest stable, ${date})` : `${r.name.padEnd(10)}${r.pinned} -> ${r.latest} (${date}; ${verdict(r)})  ${r.where}`);
  }
  for (const e of errors) console.log(`? ${e}`);
  // A toolchain that could not be read must not make the issue look better than it is: change nothing.
  if (errors.length > 0) process.exit(1);
  if (process.argv.includes("--sync-issue")) await sync(rows);
}
