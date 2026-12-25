// Every dependency of the repo, one command per job (docs/contributing.md, "Updating dependencies"):
//   bun scripts/deps.ts outdated    read-only: what is behind its latest release, per ecosystem
//   bun scripts/deps.ts toolchains  read-only: only the pinned toolchains (Rust, Go, Flutter, tauri-cli, Bun) against their latest stable
//   bun scripts/deps.ts update      move everything to its latest release (majors included), minus the holds below
// The set of manifests is the same as .github/dependabot.yml. A missing tool skips its ecosystem with a note.
// After `update`: `bun run check:changed`, fix what a major broke, or add a hold here with its reason.
import { join, resolve } from "node:path";
import { must, status, which } from "./lib/proc";

const root = resolve(import.meta.dir, "..");
const BUN_DIRS = [".", "apps/desktop", "site", "studio", "scripts", "scripts/i18n"];
// Cargo holds: crates whose version is dictated by another crate, never by us. Each has its reason next to it in the
// crate's Cargo.toml. JS holds live in .ncurc.json (`reject`).
const CARGO_HOLDS = ["windows", "windows-core", "webkit2gtk", "gtk", "gdkwayland-sys"];
const PHONE_NATIVE = ["--manifest-path", "apps/mobile/native/Cargo.toml"];
const relay = join(root, "services/push-relay");
const mobile = join(root, "apps/mobile");

/** True when the tool is there; otherwise says what is skipped. */
function has(tool: string, name: string, what: string): boolean {
  if (which(tool)) return true;
  console.log(`ℹ ${name} not installed: skipping ${what}`);
  return false;
}
const head = (title: string) => console.log(`\n== ${title}`);

// Rust, Go, Flutter, tauri-cli and Bun against their latest stable, each with its release date and the 7-day cooldown
// (scripts/toolchain-drift.ts). `--sync-issue` is the weekly workflow's: it keeps the one issue in step.
function toolchains(args: string[]) {
  head("toolchains (pinned -> latest stable)");
  must(["bun", "scripts/toolchain-drift.ts", ...args], { cwd: root });
}

function outdated() {
  head("cargo (workspace, apps/mobile/native)");
  if (has("cargo-upgrade", "cargo-edit", "cargo (cargo install cargo-edit)"))
    for (const extra of [[], PHONE_NATIVE]) {
      const p = Bun.spawnSync(["cargo", "upgrade", "--dry-run", "--incompatible", "--pinned", ...extra], { cwd: root });
      for (const line of `${p.stderr}${p.stdout}`.split("\n"))
        if (line && !line.startsWith("warning: aborting")) console.log(line);
    }
  for (const dir of BUN_DIRS) {
    head(`bun (${dir})`);
    status(["bun", "outdated"], { cwd: join(root, dir) });
  }
  head("go (services/push-relay)");
  if (has("go", "go", "go"))
    must(["go", "list", "-u", "-m", "-f", "{{if and .Update (not .Indirect)}}{{.Path}} {{.Version}} -> {{.Update.Version}}{{end}}", "all"], {
      cwd: relay,
    });
  head("flutter (apps/mobile)");
  if (has("flutter", "flutter", "flutter")) status(["flutter", "pub", "outdated"], { cwd: mobile });
  head("bundler (apps/mobile)");
  if (has("bundle", "bundle", "bundler")) status(["bundle", "outdated", "--only-explicit"], { cwd: mobile });
  toolchains([]);
  console.log("github actions: Dependabot (.github/dependabot.yml) moves the SHA pins");
}

function update() {
  if (has("cargo-upgrade", "cargo-edit", "cargo majors (cargo install cargo-edit); lockfiles only")) {
    must(["cargo", "upgrade", "--incompatible", ...CARGO_HOLDS.flatMap((c) => ["--exclude", c])], { cwd: root });
    must(["cargo", "upgrade", "--incompatible", ...PHONE_NATIVE], { cwd: root });
  }
  must(["cargo", "update"], { cwd: root });
  must(["cargo", "update", ...PHONE_NATIVE], { cwd: root });
  for (const dir of BUN_DIRS) {
    must(["bunx", "npm-check-updates", "-u", "--configFilePath", root], { cwd: join(root, dir) });
    must(["bun", "install"], { cwd: join(root, dir) });
  }
  if (has("go", "go", "go")) {
    must(["go", "get", "-u", "./..."], { cwd: relay });
    must(["go", "mod", "tidy"], { cwd: relay });
  }
  if (has("flutter", "flutter", "flutter")) must(["flutter", "pub", "upgrade", "--major-versions"], { cwd: mobile });
  if (has("bundle", "bundle", "bundler")) must(["bundle", "update"], { cwd: mobile });
  console.log(`
Next: bun run check:changed. Not moved by this script: rust-toolchain.toml, the Flutter pin in apps/mobile/pubspec.yaml,
the Go builder image (services/push-relay/Dockerfile, same minor as go.mod), TAURI_CLI_VERSION (scripts/setup.ts).
'bun scripts/deps.ts toolchains' lists which of them are behind; the weekly Toolchain drift workflow keeps an issue of it.`);
}

const [command, ...rest] = process.argv.slice(2);
if (command === "outdated") outdated();
else if (command === "toolchains") toolchains(rest);
else if (command === "update") update();
else {
  console.error("usage: bun scripts/deps.ts outdated|toolchains|update");
  process.exit(2);
}
