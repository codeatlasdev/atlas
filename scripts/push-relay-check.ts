// push-relay-check.ts: gofmt, go vet and go test for services/push-relay.
// Exits 0 with a notice when Go is not installed (as mobile-check.ts does).
import { resolve } from "node:path";
import { must, which } from "./lib/proc";

if (!which("go")) {
  console.log("ℹ Go not installed: skipping services/push-relay");
  process.exit(0);
}
const cwd = resolve(import.meta.dir, "..", "services", "push-relay");
const fmt = Bun.spawnSync([which("gofmt") ?? "gofmt", "-l", "."], { cwd, stderr: "inherit" });
if (fmt.exitCode !== 0) process.exit(fmt.exitCode ?? 1);
const bad = fmt.stdout.toString().trim();
if (bad) {
  console.error(`gofmt: the following files need formatting:\n${bad}`);
  process.exit(1);
}
must(["go", "vet", "./..."], { cwd });
must(["go", "test", "./..."], { cwd });
