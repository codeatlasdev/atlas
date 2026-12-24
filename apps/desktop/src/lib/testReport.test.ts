// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { failureBlocks } from "../../scripts/testReport.ts";

// The report is bun's own, from a real run: the reader must keep up with what the producer writes.
test("every kind of failure is listed with its file, test and reason; a passing test is not", () => {
	const dir = mkdtempSync(join(tmpdir(), "junit-"));
	writeFileSync(
		join(dir, "a.test.ts"),
		`import { describe, expect, test } from "bun:test";
		test("passes", () => {});
		describe("g", () => { test("adds <1>", () => { expect(1 + 1).toBe(3); }); });
		test("stuck", () => new Promise(() => {}), 20);`,
	);
	writeFileSync(join(dir, "b.test.ts"), `throw new Error("broke on import");`);
	const report = join(dir, "j.xml");
	Bun.spawnSync(
		[
			process.execPath,
			"test",
			"./a.test.ts",
			"./b.test.ts",
			"--reporter=junit",
			`--reporter-outfile=${report}`,
		],
		{ cwd: dir },
	);
	const [adds, stuck, imported, ...more] = failureBlocks(readFileSync(report, "utf8"));
	rmSync(dir, { recursive: true, force: true });
	expect(more).toEqual([]);
	expect(adds).toStartWith("FAILED a.test.ts › g > adds <1>\n");
	expect(adds).toContain("Expected: 3");
	expect(stuck).toContain("a.test.ts › stuck\n    test timed out");
	expect(imported).toContain("FAILED b.test.ts");
	expect(imported).toContain("broke on import");
});
