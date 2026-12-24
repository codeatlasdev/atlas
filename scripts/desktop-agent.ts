// bun run desktop:agent [--name N] [--scratch] [--stop] [--restart]
// An isolated Atlas Desktop for an agent: own HOME, hostd and debug socket, never on the user's desktop (macOS: virtual
// display, no Dock icon, no focus; Linux: its own headless sway and D-Bus session bus). Builds the debug app and the CLI
// when missing, then starts it through `atlas desktop --agent`, which prints `ATLAS_DEBUG_SOCK=<socket>`. See AGENTS.md
// "Debugging Atlas Desktop".
import { accessSync, constants, statSync } from "node:fs";
import { resolve } from "node:path";
import { must, status } from "./lib/proc";

process.chdir(resolve(import.meta.dir, ".."));
const args = process.argv.slice(2);
const atlas = "target/debug/atlas";
// Linux: the bare debug binary with the bundled frontend (`bun run desktop:build:debug`). A plain `cargo build` makes the
// same file but loads the Vite dev URL: the stamp says the binary was built bundled, and is older than the binary
// when something rebuilt it since.
// macOS: app bundle only, a DMG makes tauri's bundle_dmg.sh mount the image and open Finder on the user's screen.
const linux = process.platform === "linux";
const app = linux ? "target/debug/atlas-desktop" : "target/debug/bundle/macos/Atlas.app/Contents/MacOS/atlas-desktop";
const stamp = linux ? "target/debug/.atlas-desktop-bundled" : app;
const build = linux ? "desktop:build:debug" : "desktop:build:app";

const modified = (path: string) => statSync(path, { throwIfNoEntry: false })?.mtimeMs;
const executable = (path: string) => {
  try {
    accessSync(path, constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

if (!args.includes("--stop")) {
  if (!executable(atlas)) {
    must(["cargo", "build", "-q", "-p", "atlas-cli"]);
    status(["codesign", "-f", "-s", "-", atlas], { quiet: true }); // macOS only; elsewhere there is nothing to sign with
  }
  const built = modified(app);
  if (built === undefined || built > (modified(stamp) ?? 0)) {
    console.error(`building the debug app (first time only; rebuild with: bun run ${build})`);
    const p = Bun.spawnSync(["bun", "run", build], { stdio: ["inherit", 2, "inherit"] });
    if (p.exitCode !== 0) process.exit(p.exitCode ?? 1);
  }
}
process.exit(status([resolve(atlas), "desktop", "--agent", ...args]));
