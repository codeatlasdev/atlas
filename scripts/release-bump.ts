// Is a commit nothing but the version bump `bun run release` makes of its parent? Proven by construction: the files the
// release writes are built again from the parent's bytes with the same writers, and every other path must be untouched.
// Only the version string and the changelog date are read from the commit; its author and message never are. Anything
// unexpected (a forced-soak note, restored changelog sections, a changed mode) is "no", so the full CI runs.
import { joinNotes, parseNote, type Note } from "./changes.ts";

/** Crates with their own version and tags (`deploy-v*`, deploy-release.yml): a release never moves them. */
export const OWN_VERSION = new Set(["crates/atlas-deploy/Cargo.toml"]);

/** A crate manifest at `version` (the release's `stamp` writes it with this). */
export const stampManifest = (text: string, version: string) => text.replace(/^version = ".*"$/m, () => `version = "${version}"`);

/** Cargo.lock as `cargo update --workspace` leaves it after a bump: only the workspace's own packages move. */
const stampLock = (text: string, version: string, crates: Set<string>) =>
  text.replace(/^name = "(.*)"\nversion = ".*"\n(?!source = )/gm, (all, name) => (crates.has(name) ? `name = "${name}"\nversion = "${version}"\n` : all));

const VERSION = /^\d+\.\d+\.\d+(-(alpha|beta|rc)\.\d+)?$/;
const MANIFEST = /^crates\/[^/]+\/Cargo\.toml$/;
const NOTE = /^changes\/[^/]+\.md$/;

function git(root: string, ...args: string[]): Buffer {
  const r = Bun.spawnSync(["git", ...args], { cwd: root, stderr: "pipe", maxBuffer: 1 << 28 });
  if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")} failed: ${r.stderr.toString().trim()}`);
  return r.stdout;
}

/** The parent of `sha` when `sha` is that parent's version bump and nothing else; undefined otherwise, errors included. */
export function bumpParent(root: string, sha: string): string | undefined {
  try {
    const [, parent, second] = git(root, "rev-list", "--parents", "-n", "1", sha, "--").toString().trim().split(" ");
    if (!parent || second) return;
    const blob = (rev: string, path: string) => git(root, "cat-file", "blob", `${rev}:${path}`);
    const text = (rev: string, path: string) => blob(rev, path).toString();
    const list = (rev: string, path: string) => git(root, "ls-tree", "-r", "-z", "--name-only", rev, "--", path).toString().split("\0").filter(Boolean);

    const version = /^version = "(.*)"$/m.exec(text(sha, "crates/atlas-cli/Cargo.toml"))?.[1] ?? "";
    if (!VERSION.test(version)) return;

    const manifests = list(parent, "crates").filter((f) => MANIFEST.test(f) && !OWN_VERSION.has(f));
    const crates = new Set<string>();
    const expected = new Map<string, string | null>();
    for (const file of manifests) {
      const before = text(parent, file);
      crates.add(/^name = "(.*)"$/m.exec(before)![1]!);
      expected.set(file, stampManifest(before, version));
    }
    expected.set("Cargo.lock", stampLock(text(parent, "Cargo.lock"), version, crates));

    const notes: Note[] = [];
    for (const file of list(parent, "changes").filter((f) => NOTE.test(f)).sort()) {
      const note = parseNote(file, text(parent, file));
      if (typeof note === "string") return;
      notes.push(note);
      expected.set(file, null);
    }
    const date = text(sha, "CHANGELOG.md").split("\n").find((l) => l.startsWith(`## [${version}] - `))?.slice(`## [${version}] - `.length) ?? "";
    expected.set("CHANGELOG.md", joinNotes(text(parent, "CHANGELOG.md"), notes, version, /^\d{4}-\d{2}-\d{2}$/.test(date) ? date : "").text);

    // `:<old mode> <new mode> <old blob> <new blob> <status>\0<path>\0` for every path that differs: all the others are
    // byte for byte the parent's, so checking these is comparing the two trees.
    const diff = git(root, "diff-tree", "-r", "-z", "--no-renames", parent, sha, "--").toString().split("\0");
    const changed = new Map<string, string>();
    for (let i = 0; i + 1 < diff.length; i += 2) changed.set(diff[i + 1]!, diff[i]!);
    for (const path of changed.keys()) if (!expected.has(path)) return;
    for (const [path, content] of expected) {
      const entry = changed.get(path);
      if (content === null) {
        if (!entry?.endsWith(" D")) return;
      } else if (entry) {
        const [oldMode, newMode] = entry.slice(1).split(" ");
        if (oldMode !== newMode || !blob(sha, path).equals(Buffer.from(content))) return;
      } else if (!blob(parent, path).equals(Buffer.from(content))) return;
    }
    return parent;
  } catch (e) {
    console.error(`not a proven version bump: ${e instanceof Error ? e.message : String(e)}`);
  }
}
