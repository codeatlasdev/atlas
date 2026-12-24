// The desktop suite is the `test-one-process` modes (sorted, reversed, explicit cases), one matrix job each, running at
// the same time beside `frontend` (svelte-check, prettier, bundle). This keeps the split honest: a mode `bun run test`
// runs must have its job (a dropped one would pass CI and leak state between files unseen), `frontend` must not run the
// suite again, and every long step has its own limit so a cancelled job names the step it was in.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ONE_PROCESS_MODES } from "../apps/desktop/scripts/testWorkers.ts";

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

test("one matrix entry per mode of `bun run test`, none dropped and none added", () => {
	expect(modes.strategy!.matrix.include.map((m) => m.flag).sort()).toEqual([...ONE_PROCESS_MODES].sort());
	expect(modes.strategy!["fail-fast"]).toBe(false); // one leaking mode must not hide what the others find
});

test("the `desktop:check` job does not run the suite again", () => {
	const test = frontend.steps.find((s) => s.run?.includes("desktop:check"))!;
	expect(test.env?.ATLAS_TEST_SUITE).toBe("elsewhere");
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
