/**
 * The repo's script tests, one file per worker process: `ATLAS_HEAVY_WORKERS` (set by the heavy queue) decides how many,
 * else four or the cores, whichever is fewer. A script, because `bun run` has no `${VAR:-default}`.
 */
import { availableParallelism } from "node:os";

const workers = process.env.ATLAS_HEAVY_WORKERS || String(Math.min(4, availableParallelism()));
const p = Bun.spawnSync([process.execPath, "test", "scripts", `--parallel=${workers}`, "--timeout", "120000", ...process.argv.slice(2)], {
	stdio: ["inherit", "inherit", "inherit"],
});
process.exit(p.exitCode ?? 1);
