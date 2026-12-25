// smoke.ts: end-to-end check that `atlas dev --ci` brings a project up healthy.
// Usage: bun scripts/smoke.ts [project-dir]   (default: demo/, which needs nothing but a shell)
// Exit 0 = every service healthy, otherwise the code of the step that failed.
import { join, resolve } from "node:path";
import { must, status } from "./lib/proc";

const root = resolve(import.meta.dir, "..");
const project = process.argv[2] || join(root, "demo");
const atlas = join(root, "target/debug/atlas");

console.log(`=== Atlas smoke test ===
  project: ${project}
  atlas:   ${atlas}
[1/2] Building atlas...`);
must(["cargo", "build", "-q", "-p", "atlas-cli"], { cwd: root });
console.log("[2/2] Running atlas dev --ci...");
const code = status([atlas, "dev", "--ci", "--timeout", "60", "-d", project]);
console.log(code === 0 ? "=== PASS ===" : `=== FAIL (exit ${code}) ===`);
process.exit(code);
