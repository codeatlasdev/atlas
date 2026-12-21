// The desktop suite is split over CI jobs (#1422): the parallel suite is `frontend`, the three `test-one-process` modes
// (sorted, reversed, explicit cases) are one matrix job each, running at the same time. This keeps the split honest: a mode
// the package script runs must have its job (a dropped one would pass CI and leak state between files unseen), the parallel
// job must not run the modes again, and every long step has its own limit so a cancelled job names the step it was in.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const read = (f: string) => readFileSync(join(root, f), "utf8");
interface Step { name?: string; run?: string; env?: Record<string, string>; "timeout-minutes"?: number; uses?: string }
interface Job {
	needs?: string | string[];
	"timeout-minutes"?: number;
	strategy?: { "fail-fast"?: boolean; matrix: { include: { mode: string; flag: string }[] } };
	steps: Step[];
}
const jobs = (Bun.YAML.parse(read(".github/workflows/ci.yml")) as { jobs: Record<string, Job> }).jobs;
const frontend = jobs.frontend!;
const modes = jobs["frontend-one-process"]!;
const pkg = JSON.parse(read("apps/desktop/package.json")).scripts as Record<string, string>;

test("one matrix entry per mode of `test:one-process`, none dropped and none added", () => {
	const flags = [...pkg["test:one-process"]!.matchAll(/test-one-process\.ts((?: --[\w-]+)?)/g)].map((m) => m[1]!.trim());
	expect(modes.strategy!.matrix.include.map((m) => m.flag).sort()).toEqual([...flags].sort());
	expect(modes.strategy!["fail-fast"]).toBe(false); // one leaking mode must not hide what the others find
});

test("the parallel job does not run the one-process modes again", () => {
	const test = frontend.steps.find((s) => s.run?.includes("desktop:check"))!;
	expect(test.env?.ATLAS_TEST_ONE_PROCESS).toBe("0");
});

test("the mode job runs the package script that prepares what the tests read, with the matrix flag", () => {
	const run = modes.steps.find((s) => s.run?.includes("test:one-process-job"))!;
	expect(run.run).toContain("$MODE_FLAG");
	expect(run.env?.MODE_FLAG).toBe("${{ matrix.flag }}");
	expect(pkg["test:one-process-job"]).toMatch(/icons.*i18n:compile.*svelte-kit sync.*test-one-process\.ts$/);
});

test("the required `CI` job waits for the mode jobs too", () => {
	expect(jobs.ci!.needs).toContain("frontend-one-process");
});

test("every job of the split has a limit, and so does each of its long steps, below the job's", () => {
	for (const [name, job] of Object.entries({ frontend, "frontend-one-process": modes })) {
		const limit = job["timeout-minutes"];
		expect(limit, `${name} has no timeout-minutes`).toBeGreaterThan(0);
		const long = job.steps.filter((s) => s.run && !s.uses);
		for (const s of long.filter((s) => /desktop:check|test:one-process-job/.test(s.run!))) {
			expect(s["timeout-minutes"], `${name}: step "${s.name}" has no timeout-minutes`).toBeGreaterThan(0);
			expect(s["timeout-minutes"]!, `${name}: step "${s.name}" must end before its job`).toBeLessThan(limit!);
		}
	}
});
