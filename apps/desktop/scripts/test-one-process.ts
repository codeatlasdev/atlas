/**
 * Every desktop test file in ONE `bun test` process, in a fixed order: sorted, or with `--reverse` the opposite. `bun run
 * test` runs the files in parallel, a process each, which hides state one file leaves for the next (a fake clock, a store,
 * a mock, a stubbed global). A leak shows when its writer runs before its victim, so the two orders together catch every
 * pair, in either direction, which one run cannot; and the order is fixed because `bun test src` follows the file system's
 * directory order, which differs between machines and runs (#1186, #1190).
 */
import { Glob } from "bun";

const files = [...new Glob("src/**/*.test.ts").scanSync(".")].sort().map((f) => `./${f}`);
if (process.argv.includes("--reverse")) files.reverse();
const run = Bun.spawnSync(["bun", "test", "--conditions", "browser", "--timeout", "60000", ...files], {
	stdio: ["inherit", "inherit", "inherit"],
	env: { ...process.env, TZ: "UTC", LC_ALL: "en_US.UTF-8" },
});
process.exit(run.exitCode ?? 1);
