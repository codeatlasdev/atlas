// One-stop dev preflight: verifies tools, installs frontend deps and cargo
// subcommands when missing. Idempotent; used by desktop:dev/build and `atlas link --desktop`.
// Needs only rustup/cargo and bun (the GitHub CLI is only used by maintainers to publish).
//
// Usage: bun scripts/setup.ts [--quiet | --tauri-version]
//   --tauri-version  print the pinned tauri-cli version (also used by .github/workflows/release.yml)
import { existsSync, readFileSync, statSync, utimesSync } from "node:fs";
import { join, resolve } from "node:path";
import { must, output, status, which } from "./lib/proc";
import { python } from "./py";

// The one place the tauri-cli version is pinned.
export const TAURI_CLI_VERSION = "2.12.6";

function die(message: string): never {
  console.error(`✗ ${message}`);
  process.exit(1);
}

function main(args: string[]) {
  if (args[0] === "--tauri-version") return console.log(TAURI_CLI_VERSION);
  const quiet = args[0] === "--quiet";
  const say = (message: string) => {
    if (!quiet) console.log(message);
  };
  const root = resolve(import.meta.dir, "..");
  process.chdir(root);

  for (const [tool, hint] of [["rustup", "install Rust: https://rustup.rs"], ["cargo", "install Rust: https://rustup.rs"], ["bun", "install Bun: https://bun.sh"]] as const)
    if (!which(tool)) die(`${tool} not found (${hint})`);

  // One Bun for everyone (.bun-version, which every setup-bun step in CI reads): the startup bundle's gzip size depends on
  // the zlib the running Bun ships, so another Bun gives a different bundle budget. Warn, never change the user's Bun.
  const pin = readFileSync(".bun-version", "utf8").trim();
  if (Bun.version !== pin)
    console.error(
      `⚠ bun ${Bun.version} is installed but this repo pins ${pin} (.bun-version, the one CI runs): the bundle budget in 'bun run check' can fail on a gain or a loss that is not in the code. Install it: curl -fsSL https://bun.sh/install | bash -s "bun-v${pin}"`,
    );

  // Linux: Atlas Desktop (Tauri) links WebKitGTK; say which packages provide it instead of failing deep in cargo.
  if (process.platform === "linux" && (!which("pkg-config") || status(["pkg-config", "--exists", "webkit2gtk-4.1"], { quiet: true }) !== 0))
    die(`WebKitGTK 4.1 development files not found (needed by Atlas Desktop). Install them:
  Arch:          sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg xdotool
  Debian/Ubuntu: sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libasound2-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
  Fedora:        sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget file libappindicator-gtk3-devel librsvg2-devel libxdo-devel alsa-lib-devel
  (the CLI alone builds without them: cargo build --release -p atlas-cli)`);

  // Agent guards (docs/contributing.md "Agent guards"): the git-level backstop. core.hooksPath is shared by every worktree of
  // this clone and replaces .git/hooks, so a stale lefthook shim there (no lefthook config exists) stops warning on every commit.
  // Never overwrites a hooks path somebody else chose.
  const gitDir = output(["git", "rev-parse", "--git-dir"]);
  if (gitDir) {
    const hooks = output(["git", "config", "--get", "core.hooksPath"]);
    if (!hooks) {
      must(["git", "config", "core.hooksPath", "scripts/git-hooks"]);
      say("✓ git hooks: core.hooksPath = scripts/git-hooks (pre-push refuses main, release/*, force-push, deletes; override: docs/contributing.md)");
    } else if (hooks !== "scripts/git-hooks") {
      say(`ℹ core.hooksPath is '${hooks}': the pre-push guard is not active. Call scripts/git-hooks/pre-push from it, or: git config core.hooksPath scripts/git-hooks`);
    }
    // In the primary checkout of a clone that has worktrees, agents belong in the worktrees: say how to enforce it.
    const worktrees = output(["git", "worktree", "list", "--porcelain"]).split("\n").filter((l) => l.startsWith("worktree ")).length;
    if (gitDir === output(["git", "rev-parse", "--git-common-dir"]) && worktrees > 1 && output(["git", "config", "--get", "atlas.agentWrites"]) !== "deny")
      say("ℹ This is the primary checkout of a clone with worktrees. To keep agents out of it: git config atlas.agentWrites deny");
  }

  const front = "apps/desktop";
  const modules = statSync(join(front, "node_modules"), { throwIfNoEntry: false });
  if (!modules?.isDirectory() || (statSync(join(front, "bun.lock"), { throwIfNoEntry: false })?.mtimeMs ?? 0) > modules.mtimeMs) {
    say(`▶ bun install (${front})`);
    const p = Bun.spawnSync([which("bun")!, "install", "--frozen-lockfile", "--cwd", front], { stdout: "ignore", stderr: "inherit" });
    if (p.exitCode !== 0) process.exit(p.exitCode ?? 1);
    utimesSync(join(front, "node_modules"), new Date(), new Date());
  }

  // Atlas Mobile (apps/mobile) needs Flutter; everything else works without it.
  if (!which("flutter")) say("ℹ Flutter not found: apps/mobile is skipped by the gate (https://docs.flutter.dev/get-started/install)");
  // release:test (`bun run check`) runs the release manifest checks in Python 3.
  if (!python()) say("ℹ Python 3 not found: release:test needs it (https://www.python.org/downloads/; on Windows not the Microsoft Store alias)");
  // services/push-relay needs Go; everything else works without it.
  if (!which("go")) say("ℹ Go not found: services/push-relay is skipped by the gate (https://go.dev/doc/install)");

  const cargoTool = (bin: string, crate: string, extra: string[] = []) => {
    if (which(bin)) return;
    say(`▶ cargo install ${crate}`);
    must(["cargo", "install", crate, ...extra, "--locked"]);
  };
  cargoTool("cargo-tauri", "tauri-cli", ["--version", TAURI_CLI_VERSION]);
  cargoTool("cargo-deny", "cargo-deny");
  cargoTool("cargo-nextest", "cargo-nextest");
  // Workflow linters for `bun run check` (scripts/lint-workflows.ts). Homebrew on macOS (and Linuxbrew);
  // otherwise zizmor through cargo and actionlint through Go.
  if (!which("zizmor")) {
    say("▶ install zizmor");
    must(which("brew") ? ["brew", "install", "zizmor"] : ["cargo", "install", "zizmor", "--locked"]);
  }
  if (!which("actionlint")) {
    say("▶ install actionlint");
    const module = "github.com/rhysd/actionlint/cmd/actionlint@v1.7.12"; // same as ci.yml
    if (which("brew")) must(["brew", "install", "actionlint"]);
    else if (which("go")) must(["go", "install", module]);
    else die(`actionlint not found (brew install actionlint, or go install ${module})`);
  }

  say(`✓ toolchain ready (${output(["cargo", "tauri", "--version"])})`);

  // Advice only: target/ has no GC (docs/build-perf.md); never delete here.
  if (existsSync("target") && Number(output(["du", "-sk", "target"]).split("\t")[0]) > 20 * 1024 * 1024)
    say(`target/ is ${output(["du", "-sh", "target"]).split("\t")[0]}; run: bun run sweep`);
}

if (import.meta.main) main(process.argv.slice(2));
