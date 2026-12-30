/**
 * The repo's script tests, one file per worker process: `ATLAS_HEAVY_WORKERS` (set by the heavy queue) decides how many,
 * else four or the cores, whichever is fewer. A script, because `bun run` has no `${VAR:-default}`.
 */
import { availableParallelism } from "node:os";
import { join } from "node:path";

// scripts/pager-restyle-probe.ts compiles a component with the desktop's own Svelte, which a new worktree does not have.
const app = join(import.meta.dir, "../apps/desktop");
const install = Bun.spawnSync([process.execPath, "install", "--frozen-lockfile", "--silent"], { cwd: app, stdio: ["inherit", "inherit", "inherit"] });
if (install.exitCode !== 0) process.exit(install.exitCode ?? 1);

const workers = process.env.ATLAS_HEAVY_WORKERS || String(Math.min(4, availableParallelism()));
const p = Bun.spawnSync([process.execPath, "test", "scripts", `--parallel=${workers}`, "--timeout", "120000", ...process.argv.slice(2)], {
	stdio: ["inherit", "inherit", "inherit"],
});
process.exit(p.exitCode ?? 1);
