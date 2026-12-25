/**
 * The desktop suite: every test file in ONE `bun test` process, in a fixed order: sorted, or with `--reverse` the
 * opposite. A process per file (`--parallel`) hides state one file leaves for the next (a fake clock, a store, a mock, a
 * stubbed global). A leak shows when its writer runs before its victim, so the two orders together catch every pair, in
 * either direction, which one run cannot; and the order is fixed because `bun test src` follows the file system's
 * directory order, which differs between machines and runs (#1186, #1190). The two runs are the whole suite: there is no
 * third, parallel one, and no shards (two files in different shards would never meet).
 *
 * `--cases` runs the explicit file lists of leaks that need something between the writer and the victim, which neither
 * order puts there, each with a deadline (a leak that spins never ends on its own).
 */
import { Glob } from "bun";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { failureBlocks } from "./testReport.ts";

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
/** The failures of every run so far, printed last: they end the log. */
const failures: string[] = [];
const reports = mkdtempSync(join(tmpdir(), "atlas-desktop-junit-"));
function bunTest(files: string[], timeout?: number): number {
	const report = join(reports, `${failures.length}.xml`);
	rmSync(report, { force: true });
	const code =
		Bun.spawnSync(
			[
				"bun", "test", "--conditions", "browser", "--timeout", "60000",
				"--reporter=junit", `--reporter-outfile=${report}`,
				...files.map((f) => `./${f}`),
			],
			{ stdio: ["inherit", "inherit", "inherit"], env, timeout },
		).exitCode ?? 1;
	if (code !== 0) {
		let found: string[] = [];
		try {
			found = failureBlocks(readFileSync(report, "utf8"));
		} catch {
			// No report: the run died or was stopped before writing it.
		}
		failures.push(
			...(found.length
				? found
				: [`FAILED: bun test ended with ${code} and named no failed test (a crash, a hang or an error outside a test): see the last file above`]),
		);
	}
	return code;
}
function end(code: number): never {
	rmSync(reports, { recursive: true, force: true });
	if (failures.length) console.error(`\n${failures.length} failure(s):\n\n${failures.join("\n\n")}`);
	process.exit(code);
}

if (process.argv.includes("--cases")) {
	let failed = 0;
	for (const files of CASES) {
		const code = bunTest(files, CASE_DEADLINE_MS);
		if (code !== 0) {
			failures.push(
				`FAILED: leak case (exit ${code}, deadline ${CASE_DEADLINE_MS / 1000}s): ${files.join(" ")}`,
			);
			failed++;
		}
	}
	end(failed ? 1 : 0);
}

const files = [...new Glob("{src,gallery}/**/*.test.ts").scanSync(".")].sort();
if (process.argv.includes("--reverse")) files.reverse();
end(bunTest(files));
