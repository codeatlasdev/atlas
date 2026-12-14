/**
 * Every desktop test file in ONE `bun test` process, in a fixed order: sorted, or with `--reverse` the opposite. `bun run
 * test` runs the files in parallel, a process each, which hides state one file leaves for the next (a fake clock, a store,
 * a mock, a stubbed global). A leak shows when its writer runs before its victim, so the two orders together catch every
 * pair, in either direction, which one run cannot; and the order is fixed because `bun test src` follows the file system's
 * directory order, which differs between machines and runs (#1186, #1190).
 *
 * `--cases` runs the explicit file lists of leaks that need something between the writer and the victim, which neither
 * order puts there, each with a deadline (a leak that spins never ends on its own).
 */
import { Glob } from "bun";

// Add a list when a leak is found that sorted/reversed cannot show; say which file leaks and which one it hurts.
const CASES: string[][] = [
	// chatReadAloud.test.ts left a dictation polling the shell on a timer; once a slow file had passed, taskImages.test.ts's
	// fake `invoke` fed it "audio" forever and the process grew to 12 GB (#1195).
	[
		"src/lib/crew/chat/chatReadAloud.test.ts",
		"src/lib/editor/detect.test.ts",
		"src/lib/crew/chat/taskImages.test.ts",
	],
];
const CASE_DEADLINE_MS = 120_000;

const env = { ...process.env, TZ: "UTC", LC_ALL: "en_US.UTF-8" };
const bunTest = (files: string[], timeout?: number) =>
	Bun.spawnSync(
		["bun", "test", "--conditions", "browser", "--timeout", "60000", ...files.map((f) => `./${f}`)],
		{
			stdio: ["inherit", "inherit", "inherit"],
			env,
			timeout,
		},
	).exitCode ?? 1;

if (process.argv.includes("--cases")) {
	let failed = 0;
	for (const files of CASES) {
		const code = bunTest(files, CASE_DEADLINE_MS);
		if (code !== 0) {
			console.error(
				`leak case failed (exit ${code}, deadline ${CASE_DEADLINE_MS / 1000}s): ${files.join(" ")}`,
			);
			failed++;
		}
	}
	process.exit(failed ? 1 : 0);
}

const files = [...new Glob("src/**/*.test.ts").scanSync(".")].sort();
if (process.argv.includes("--reverse")) files.reverse();
process.exit(bunTest(files));
