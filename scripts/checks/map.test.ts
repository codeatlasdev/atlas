// Gate parity: the map (scripts/checks/map.ts) is the one list of checks, and `bun run check`, `bun run check:changed`
// and CI must agree with it. These tests fail when CI gains a job, a gated area or a check command the map does not
// know, or when the map names something CI does not run, with the line to add or remove in the message.
import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { CI_OFF, MACOS_LEFT_OUT } from "../pr-merge-decide.ts";
import { AREAS, CHECKS, CI_RUNS_ALL, EMBEDS, IGNORE, OVERLAY } from "./map.ts";
import { classify } from "./plan.ts";

const root = join(import.meta.dir, "..", "..");
const read = (f: string) => readFileSync(join(root, f), "utf8");
interface Step {
	id?: string;
	uses?: string;
	run?: string;
	shell?: string;
	with?: Record<string, unknown>;
}
interface Job {
	if?: string;
	needs?: string[];
	outputs?: Record<string, string>;
	steps?: Step[];
}
const yaml = <T>(f: string) => Bun.YAML.parse(read(f)) as T;

const ci = yaml<{ jobs: Record<string, Job> }>(".github/workflows/ci.yml");
const jobs = ci.jobs;
/** They only wait for what CircleCI's Mac says of the job they are named after. */
const ASKS = Object.keys(jobs).filter((j) => j.endsWith("-circleci"));
const INFRA = new Set(["plan", "ci", ...ASKS]);
/** The cheap first job: it runs on every change and gates its checks step by step. */
const GATE = "gate";
/** The gate's checks that run whatever changed. */
const ALWAYS = new Set(["ci-map", "changelog"]);
const jobNames = Object.keys(jobs).filter((j) => !INFRA.has(j));
const pkg = JSON.parse(read("package.json"));

/** Whitespace-collapsed command text with the differences between a dev machine and a runner removed. */
const norm = (s: string) => s.replace(/\s+/g, " ").replaceAll(" --profile ci", "").replace(/ --partition \S+/, "").replaceAll(" --no-fail-fast", "").trim();

/** Every command line a job runs, composite actions included, plus the actions it uses. */
function jobLines(name: string): string[] {
	const out: string[] = [];
	for (const step of jobs[name]!.steps ?? []) {
		if (step.run) out.push(...String(step.run).split("\n"));
		if (step.uses) {
			out.push(step.uses);
			if (String(step.uses).startsWith("./")) {
				const action = yaml<{ runs: { steps?: Step[] } }>(`${step.uses.slice(2)}/action.yml`);
				for (const s of action.runs.steps ?? []) if (s.run) out.push(...String(s.run).split("\n"));
			}
		}
	}
	return out.map((l) => norm(l)).filter((l) => l && !l.startsWith("#"));
}

/** What a check looks like in CI's job text. */
const needle = (k: (typeof CHECKS)[number]) => norm(k.ciRun ?? k.cmd!.replaceAll("{cargo-lib}", "--workspace").replaceAll("{cargo}", "--workspace"));
const checksOf = (job: string) => CHECKS.filter((k) => k.ci.includes(job));

describe("ci.yml and the map list the same jobs", () => {
	test("every CI job is run by a check of the map", () => {
		for (const j of jobNames) {
			expect(checksOf(j).length, `ci.yml job \`${j}\` has no check in scripts/checks/map.ts: add one with ci: ["${j}"] (no cmd + a why when a dev machine cannot run it)`).toBeGreaterThan(0);
		}
	});

	test("every job a check names exists in ci.yml", () => {
		for (const k of CHECKS) for (const j of k.ci) expect(jobNames, `check \`${k.id}\` names ci job \`${j}\`, which ci.yml does not have`).toContain(j);
	});

	test("the one required check, `CI`, waits for every job", () => {
		expect([...ci.jobs.ci!.needs!].sort()).toEqual(["plan", ...ASKS, ...jobNames].sort());
	});
});

// The Rust gate is split over matrix shards: a shard left out of the matrix, or a partition count that disagrees with
// it, would silently run only part of the suite.
describe("the sharded Rust gate runs the whole suite", () => {
	for (const j of ["rust-linux"]) {
		test(`${j}: the matrix has every shard of the count the gate is told`, () => {
			const job = jobs[j] as Job & { strategy: { matrix: { shard: string } } };
			const count = Number(job.steps!.find((s) => s.uses === "./.github/actions/rust-gate")!.with!.shards);
			const full = [...job.strategy.matrix.shard.matchAll(/'(\[[\d, ]+\])'/g)].at(-1)![1]!;
			expect(JSON.parse(full)).toEqual(Array.from({ length: count }, (_, i) => i + 1));
		});
	}

	test("the gate partitions the tests by the shard, and clippy and the doctests run in one shard each", () => {
		const { steps } = yaml<{ runs: { steps: (Step & { name: string; if?: string })[] } }>(".github/actions/rust-gate/action.yml").runs;
		const step = (name: string) => steps.find((s) => s.name === name)!;
		expect(step("Test").run).toContain('--partition "hash:$SHARD/$SHARDS"');
		expect(step("Clippy").if).toContain("inputs.shard == '1'");
		expect(step("Doctests").if).toContain("inputs.shard == inputs.shards");
	});
});

// A dispatch may leave macOS out for a topic branch. Such a run must say so in its name, never produce the required
// `CI` check, and be recognisable to pr:merge and ci-passed.ts.
describe("a run that leaves macOS out cannot pass for a full one", () => {
	const off = "github.event_name == 'workflow_dispatch' && !inputs.macos";
	const raw = yaml<{ "run-name": string; on: { workflow_dispatch: { inputs: { macos: { default: boolean } } } } }>(".github/workflows/ci.yml");

	test("macOS runs unless a dispatch turns it off, and only the macOS job reads that", () => {
		expect(raw.on.workflow_dispatch.inputs.macos.default).toBe(true);
		// Every job that takes a macOS runner, and no other: they are what such a run is meant to leave alone.
		const onMac = jobNames.filter((j) => JSON.stringify(jobs[j]).includes("macos-latest"));
		expect(onMac).toContain("rust-macos");
		for (const j of [...onMac, ...ASKS]) expect(String(jobs[j]!.if)).toContain("(github.event_name != 'workflow_dispatch' || inputs.macos)");
		for (const j of jobNames.filter((x) => !onMac.includes(x))) expect(String(jobs[j]!.if)).not.toContain("inputs.macos");
	});

	test("the run and the aggregate check are renamed, with the marker pr:merge and ci-passed.ts read", () => {
		expect(raw["run-name"]).toContain("!inputs.macos && format('CI [macOS left out]");
		expect(raw["run-name"]).toContain(MACOS_LEFT_OUT);
		expect((jobs.ci as Job & { name: string }).name).toBe(`\${{ ${off} && 'CI (macOS left out)' || 'CI' }}`);
	});
});

// CI off (2026-12-29): a green run that tested nothing must say so in its name, for the scripts that read runs.
describe("a run while CI is off cannot pass for a test", () => {
	test("every run that is not a dispatch carries the marker, and runs no job but the required check", () => {
		const name = yaml<{ "run-name": string }>(".github/workflows/ci.yml")["run-name"];
		expect(name).toContain(`github.event_name != 'workflow_dispatch' && format('CI ${CI_OFF} {0}'`);
		expect(String(jobs.plan!.if)).toBe("${{ github.event_name == 'workflow_dispatch' }}");
	});
});

// Superseded topic heads piled up and held runners. The two expressions use only operators JavaScript shares with
// GitHub's, so they are evaluated here for real events.
describe("a newer run cancels the one it supersedes, and only that one", () => {
	const { concurrency } = yaml<{ concurrency: { group: string; "cancel-in-progress": string } }>(".github/workflows/ci.yml");
	type Event = { event_name: string; ref: string; number?: number; macos?: boolean };
	const evaluate = (text: string, e: Event) =>
		text.replace(/\$\{\{(.*?)\}\}/g, (_m, expr: string) =>
			String(
				new Function("github", "inputs", "startsWith", `return (${expr});`)(
					{ workflow: "CI", event_name: e.event_name, ref: e.ref, event: { pull_request: { number: e.number } } },
					{ macos: e.macos ?? null },
					(a: string, b: string) => a.startsWith(b),
				),
			),
		);
	const group = (e: Event) => evaluate(concurrency.group, e);
	const cancels = (e: Event) => evaluate(concurrency["cancel-in-progress"], e) === "true";
	const dispatch = (ref: string, macos = true): Event => ({ event_name: "workflow_dispatch", ref, macos });

	test("a dispatch on a topic branch replaces the older one of the same kind", () => {
		const e = dispatch("refs/heads/perf/x", false);
		expect(cancels(e)).toBe(true);
		expect(group(e)).toBe(group({ ...e }));
	});

	test("a full run and one without macOS never cancel each other", () => {
		expect(group(dispatch("refs/heads/perf/x", true))).not.toBe(group(dispatch("refs/heads/perf/x", false)));
	});

	test("main and release branches are never cancelled; pull requests still are", () => {
		for (const ref of ["refs/heads/main", "refs/heads/release/1.5"]) {
			expect(cancels(dispatch(ref))).toBe(false);
			expect(cancels({ event_name: "push", ref })).toBe(false);
		}
		expect(cancels({ event_name: "pull_request", ref: "refs/pull/7/merge", number: 7 })).toBe(true);
	});
});

describe("areas and the plan job", () => {
	const used = (job: string) => [...new Set([...String(jobs[job]!.if ?? "").matchAll(/needs\.plan\.outputs\.(\w+)/g)].map((m) => m[1]!))].filter((a) => a !== "tested").sort();

	test("the plan job outputs exactly the areas of the map (and `tested`)", () => {
		const outputs = jobs.plan!.outputs!;
		expect(Object.keys(outputs).sort()).toEqual(["tested", ...Object.keys(AREAS)].sort());
		for (const [k, v] of Object.entries(outputs)) if (k !== "tested") expect(v).toBe(`\${{ steps.paths.outputs.${k} }}`);
	});

	test("a job runs when the areas of its checks changed, no more and no fewer", () => {
		for (const j of jobNames.filter((x) => x !== GATE)) {
			const areas = [...new Set(checksOf(j).map((k) => k.area))].sort();
			expect(used(j), `ci.yml job \`${j}\`: its \`if\` must test needs.plan.outputs.<area> for ${areas.join(", ")} (the areas of its checks in scripts/checks/map.ts)`).toEqual(areas);
		}
	});

	// Only a push to main saves a cache, and a main push whose tree its pull request tested skips what `tested` guards.
	// The Windows job was guarded: its cache stayed on an old Cargo.lock and every run compiled for 9 to 12 minutes.
	test("a job that saves the cargo cache also runs on a push that is already tested", () => {
		const saves = jobNames.filter((j) => jobs[j]!.steps?.some((s) => (s as { uses?: string }).uses === "./.github/actions/rust-gate"));
		expect(saves).toEqual(["rust-macos", "rust-linux", "rust-windows"]);
		for (const j of saves) expect(String(jobs[j]!.if), `ci.yml job \`${j}\``).not.toContain("outputs.tested");
	});

	test("the gate always runs, and each of its checks only when its area changed", () => {
		expect(jobs[GATE]!.if).toBeUndefined();
		for (const k of checksOf(GATE)) {
			const step = jobs[GATE]!.steps!.find((s) => String(s.run ?? "").includes(needle(k))) as Step & { if?: string };
			expect(step, `gate runs no step with \`${needle(k)}\``).toBeDefined();
			if (!ALWAYS.has(k.id)) expect(step.if, k.id).toContain(`needs.plan.outputs.${k.area} == 'true'`);
		}
	});

	// A heavy job that does not wait for the gate spends its runner on a change a two-minute check already refused.
	test("every other job waits for the gate", () => {
		for (const j of jobNames.filter((x) => x !== GATE)) expect([jobs[j]!.needs].flat(), j).toContain(GATE);
	});

	test("every area gates a job", () => {
		for (const a of Object.keys(AREAS)) {
			expect(CHECKS.some((k) => k.area === a), `area \`${a}\` has no check`).toBe(true);
		}
	});

	test("the plan step is scripts/ci-plan.ts, the map's reader, with pipefail so a failed plan fails the job", () => {
		const steps = jobs.plan!.steps!;
		const step = steps.find((s) => s.id === "paths")!;
		expect(step.run).toContain("bun scripts/ci-plan.ts");
		expect(step.shell).toBe("bash");
		expect(steps.some((s) => s.uses?.startsWith("oven-sh/setup-bun@"))).toBe(true);
		expect(steps.find((s) => s.uses?.startsWith("actions/checkout@"))!.with!["fetch-depth"]).toBe(0);
	});
});

describe("check commands match what CI runs", () => {
	test("each check's command is in the text of every job that runs it", () => {
		for (const k of CHECKS) {
			for (const j of k.ci) {
				const text = jobLines(j).join("\n");
				expect(text, `check \`${k.id}\` (${needle(k)}) is not run by ci.yml job \`${j}\`: change the map or the job so they agree`).toContain(needle(k));
			}
		}
	});

	// The reverse: a command added to a job without the map.
	const CHECKY = /^(bun run |bun test |bun scripts\/|scripts\/|cargo (fmt|clippy|nextest|test|deny) |sudo -E )/;
	test("every check-like command a job runs belongs to a check of the map", () => {
		for (const j of jobNames) {
			for (const line of jobLines(j)) {
				// Building tests is not a check, and neither is fetching the browser they run or the tools a package is made with.
				if (!CHECKY.test(line) || line.includes("--no-run") || line === "bun scripts/browser.ts" || line.startsWith("bun scripts/release-tools.ts ")) continue;
				const known = checksOf(j).some((k) => line.includes(needle(k)));
				expect(known, `ci.yml job \`${j}\` runs \`${line}\`, which scripts/checks/map.ts does not know: add a check for it (ci: ["${j}"])`).toBe(true);
			}
		}
	});

	test("`bun run check` is the map's runner, so a check added to the map is in the gate", () => {
		expect(pkg.scripts.check).toBe("bun scripts/check.ts");
		expect(pkg.scripts["check:changed"]).toBe("bun scripts/check-changed.ts");
	});

	test("jscpd's threshold is 1.5%, the number AGENTS.md and CI promise", () => {
		expect(JSON.parse(read(".jscpd.json")).threshold).toBeLessThanOrEqual(1.5);
	});
});

describe("the map itself", () => {
	test("ids are unique, areas exist, a check without a command says why a dev machine cannot run it", () => {
		const ids = CHECKS.map((k) => k.id);
		expect(new Set(ids).size).toBe(ids.length);
		for (const k of CHECKS) {
			expect(Object.keys(AREAS), `check ${k.id}`).toContain(k.area);
			expect(k.ci.length, `check ${k.id} runs in no CI job`).toBeGreaterThan(0);
			if (!k.cmd) {
				expect(k.why?.length ?? 0, `check ${k.id} has no cmd and no why`).toBeGreaterThan(20);
				expect(k.ciRun, `check ${k.id} has no cmd: ciRun says what CI runs`).toBeTruthy();
			}
		}
		for (const a of Object.keys(OVERLAY)) expect(Object.keys(AREAS)).toContain(a);
	});

	test("every command is something that exists: a package.json script, a repo script or cargo/bun itself", () => {
		for (const k of CHECKS) {
			for (const m of (k.cmd ?? "").matchAll(/bun run ([\w:-]+)/g)) expect(Object.keys(pkg.scripts), `${k.id}: bun run ${m[1]}`).toContain(m[1]);
			for (const m of (k.cmd ?? "").matchAll(/(scripts\/[\w./-]+\.(sh|ts))/g)) expect(existsSync(join(root, m[1]!)), `${k.id}: ${m[1]}`).toBe(true);
		}
	});

	test("every area glob is syntactically usable and the crates it embeds are directories", () => {
		for (const g of [...Object.values(AREAS).flat(), ...Object.values(OVERLAY).flat(), ...IGNORE, ...CI_RUNS_ALL]) {
			expect(() => new Bun.Glob(g), g).not.toThrow();
			expect(g.startsWith("/") || g.includes("\\"), g).toBe(false);
		}
		for (const [, crate] of EMBEDS) expect(existsSync(join(root, "crates", crate, "Cargo.toml")), crate).toBe(true);
	});

	// Incident: studio/ was in no area, so a change to the site's film ran the whole Rust suite.
	test("every file of the repo is claimed by an area or ignored", () => {
		const ls = Bun.spawnSync(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root });
		const files = ls.stdout.toString().split("\0").filter(Boolean);
		expect(files.length).toBeGreaterThan(1000);
		expect(classify(files).unclaimed, "add a glob to the area that reads them in scripts/checks/map.ts, or to IGNORE").toEqual([]);
	});

	test("the film studio and the site run no Rust check", () => {
		const { areas } = classify(["studio/AGENTS.md", "studio/films/tour/film.ts", "site/src/pages/index.astro"]);
		expect([areas.rust!.on, areas.app!.on, areas.mobile!.on]).toEqual([false, false, false]);
		expect([areas.scripts!.on, areas.site!.on]).toEqual([true, true]);
	});
});
