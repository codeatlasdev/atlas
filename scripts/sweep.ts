// Reclaim target/: intermediate artifacts live in target/build (.cargo/config.toml build-dir) and
// the next build recreates them. Final binaries (target/debug/atlas, ...) stay. --dry-run: sizes only.
import { existsSync, rmSync } from "node:fs";
import { resolve } from "node:path";
import { status, which } from "./lib/proc";

const cwd = resolve(import.meta.dir, "..");
const GONE = ["target/build", "target/rust-analyzer"];
if (!existsSync(resolve(cwd, "target"))) {
  console.log("no target/");
  process.exit(0);
}
// Sizes come from `du`; without one (Windows outside Git Bash) the sweep still runs, only unmeasured.
const sizes = () => {
  if (which("du")) status(["du", "-sh", ...["target", ...GONE].filter((p) => existsSync(resolve(cwd, p)))], { cwd });
};

sizes();
if (process.argv[2] === "--dry-run") process.exit(0);
for (const dir of GONE) rmSync(resolve(cwd, dir), { recursive: true, force: true });
console.log("after:");
sizes();
