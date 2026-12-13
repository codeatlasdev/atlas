/**
 * Every desktop test file in ONE `bun test` process, in sorted order. `bun run test` runs the files in parallel, a process
 * each, which hides state one file leaves for the next (a fake clock, a store, a mock); this run keeps them honest. The
 * order is fixed because `bun test src` follows the file system's directory order, which differs between machines and
 * checkouts, so a leak would fail CI in one run and pass in the next (#1186).
 */
import { Glob } from "bun";

const files = [...new Glob("src/**/*.test.ts").scanSync(".")].sort().map((f) => `./${f}`);
const run = Bun.spawnSync(["bun", "test", "--conditions", "browser", "--timeout", "60000", ...files], {
	stdio: ["inherit", "inherit", "inherit"],
	env: { ...process.env, TZ: "UTC", LC_ALL: "en_US.UTF-8" },
});
process.exit(run.exitCode ?? 1);
